//! Manual plugin control is opt-in for each login and session. Passive history
//! reads can offer Continue, but cannot resolve agents or submit work.
use super::{Gateway, Shared, Verified, disabled, error, plugin_read, valid_id};
use crate::uploads::{MAX_FILES, UploadStore};
use axum::{
    Extension, Json, Router,
    extract::{Query, RawQuery, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use bridge_providers::{
    deepseek::{
        Answer, ControlState, ExpectedGoal, GoalChange, Message, Mode, Operation, Selection,
    },
    workspace::ReferenceInput,
};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, VecDeque},
    sync::Mutex,
    time::{Duration, Instant},
};
use uuid::Uuid;

mod prediction;

struct Binding {
    id: Uuid,
    login: String,
    generation: Uuid,
    session: String,
    owner: [u8; 32],
    created: Instant,
    updated: Instant,
}

#[derive(Default)]
pub(crate) struct Controls {
    sessions: Mutex<VecDeque<Binding>>,
    // Drain independent samples on disable, without holding up Stop or approvals.
    pub(in crate::api) samples: tokio::sync::RwLock<crate::api::prediction::Samples>,
    // Disabling the one registered profile drains the native dispatch first.
    pub(crate) dispatch: tokio::sync::Mutex<()>,
    // A reader must not revoke the old owner between a native selection and the
    // confirmed local binding update. Other native commands stay independent.
    selection: tokio::sync::RwLock<()>,
}

mod fork;
pub(in crate::api) mod projects;

impl Controls {
    pub(in crate::api) fn clear(&self) {
        self.sessions.lock().unwrap().clear();
    }

    fn attach(&self, login: String, generation: Uuid, session: String, state: &ControlState) {
        let mut sessions = self.sessions.lock().unwrap();
        sessions.retain(|b| b.session != session || b.login != login);
        sessions.push_front(Binding {
            id: Uuid::new_v4(),
            login,
            generation,
            session,
            owner: state.owner,
            created: Instant::now(),
            updated: Instant::now(),
        });
        sessions.truncate(64);
    }

    // Gate control-only reads before contacting the plugin. Native state must
    // still prove the same binding after the read, including its owner.
    fn attached(&self, login: &str, generation: Uuid, session: &str) -> Option<Uuid> {
        self.sessions
            .lock()
            .unwrap()
            .iter()
            .find(|b| {
                b.login == login
                    && b.generation == generation
                    && b.session == session
                    && b.created.elapsed() < Duration::from_secs(3600)
            })
            .map(|b| b.id)
    }

    fn binding(
        &self,
        login: &str,
        generation: Uuid,
        session: &str,
        state: &ControlState,
        started: Instant,
    ) -> Option<Uuid> {
        let mut sessions = self.sessions.lock().unwrap();
        // A detached snapshot that started before Continue must never retire
        // a binding issued while that read was still in flight.
        sessions.retain(|b| {
            b.created.elapsed() < Duration::from_secs(3600)
                && (b.session != session
                    || b.login != login
                    || b.updated > started
                    || (state.ready && b.generation == generation && b.owner == state.owner))
        });
        sessions
            .iter()
            .find(|b| b.session == session && b.login == login && b.updated <= started)
            .map(|b| b.id)
    }

    fn confirm_selection(&self, binding: Uuid, owner: [u8; 32]) -> bool {
        let mut sessions = self.sessions.lock().unwrap();
        let Some(current) = sessions.iter_mut().find(|b| b.id == binding) else {
            return false;
        };
        current.owner = owner;
        current.updated = Instant::now();
        true
    }

    fn detach_session(&self, generation: Uuid, session: &str) {
        self.sessions
            .lock()
            .unwrap()
            .retain(|binding| binding.generation != generation || binding.session != session);
    }
}

fn observe(
    session: &str,
) -> impl FnOnce(Verified) -> Result<(Verified, ControlState), super::Failure> + use<> {
    let session = session.to_owned();
    move |plugin| {
        let state = plugin_read(plugin.observe_control(&session))
            .map_err(|_| super::Failure::Unavailable)?;
        Ok((plugin, state))
    }
}

fn revision(login: &str, generation: Uuid, binding: Option<Uuid>, state: &ControlState) -> String {
    let bytes = serde_json::to_vec(&(login, generation, binding, state.version)).unwrap();
    hex::encode(Sha256::digest(bytes))
}

pub(in crate::api) async fn decorate(
    service: &Gateway,
    login: &str,
    generation: Uuid,
    session: &str,
    meta: &mut Value,
) {
    if !service.local_management {
        return;
    }
    let _selection = service.deepseek_controls.selection.read().await;
    let started = Instant::now();
    // A burst of prefetch reads must not clear a draft or disable the
    // composer while the file picker is open.
    let Ok((_, state)) = service
        .deepseek
        .read_waiting(generation, observe(session))
        .await
    else {
        if super::workspace_root(service, session, generation)
            .await
            .is_ok()
        {
            meta["access"]["workspaceScope"] = json!("project");
        }
        return;
    };
    if !service.auth.active_owner(login)
        || !service.deepseek.active(generation)
        || !state.matches_page(meta)
    {
        return;
    }
    let binding = service
        .deepseek_controls
        .binding(login, generation, session, &state, started);
    if state.archived {
        // Restoring membership is a registry operation. Never attach a writer
        // or expose its workspace while displaying archived history.
        if state.can_unarchive() {
            meta["controlRevision"] = json!(revision(login, generation, None, &state));
            meta["capabilities"]["unarchive"] = json!(true);
        }
        return;
    }
    meta["access"]["workspaceScope"] = json!("project");
    meta["connected"] = json!(true);
    meta["controlRevision"] = json!(revision(login, generation, binding, &state));
    let Some(binding) = binding else {
        meta["connectionState"] = json!("detached");
        meta["capabilities"]["resume"] = json!(true);
        meta["access"]["canReconnect"] = json!(true);
        return;
    };
    let cards = state.cards(binding);
    meta["draftAccountIdentity"] = json!(hex::encode(state.account_scope));
    state.project_modes(meta);
    state.project_permissions(meta);
    state.project_maintenance(meta);
    if let Some(hint) = prediction::hint(login, generation, binding, &state) {
        meta["composerPrediction"] = hint;
    }
    meta["modelCatalogIdentity"] = json!(state.catalog_identity);
    if let Some(caps) = meta["capabilities"].as_object_mut() {
        caps.extend(state.model_capabilities());
    }
    meta["controlScope"] = json!("session");
    meta["connectionState"] = json!("ready");
    meta["runtimeKnown"] = json!(true);
    meta["status"] = json!(if state.active { "active" } else { "idle" });
    meta["readOnly"] = json!(false);
    meta["access"]["readOnly"] = json!(false);
    meta["access"]["canSend"] = json!(state.can_send);
    meta["access"]["canInterrupt"] = json!(state.can_stop);
    meta["access"]["canApprove"] = json!(!cards.is_empty());
    meta["capabilities"]["send"] = json!(state.can_send);
    meta["capabilities"]["attachments"] = json!(state.can_send && state.supports_images);
    meta["capabilities"]["skills"] = json!(state.can_send && state.supports_skills());
    meta["capabilities"]["projectReferences"] = json!(state.can_send);
    meta["capabilities"]["stop"] = json!(state.can_stop);
    meta["capabilities"]["interrupt"] = json!(state.can_stop);
    meta["capabilities"]["approve"] = json!(!cards.is_empty());
    meta["requests"] = Value::Array(cards);
}

pub(in crate::api) async fn scoped_upload<T: Send + 'static>(
    service: &Gateway,
    headers: &HeaderMap,
    session: &str,
    operation: impl FnOnce(UploadStore, Uuid) -> Result<T, String> + Send + 'static,
) -> Result<T, Response> {
    if !service.local_management || !valid_id(session) {
        return Err(disabled());
    }
    let login = service.auth.session_owner(headers).ok_or_else(disabled)?;
    let generation = service.deepseek.current().ok_or_else(disabled)?.generation;
    let expected = service
        .deepseek_controls
        .attached(&login, generation, session)
        .ok_or_else(disabled)?;
    let scope = || async {
        let _selection = service.deepseek_controls.selection.read().await;
        let started = Instant::now();
        let (_, state) = service
            .deepseek
            .read_waiting(generation, observe(session))
            .await
            .map_err(|_| changed())?;
        if !state.supports_images
            || !service.auth.active_owner(&login)
            || !service.deepseek.active(generation)
        {
            return Err(disabled());
        }
        service
            .deepseek_controls
            .binding(&login, generation, session, &state, started)
            .filter(|binding| *binding == expected)
            .ok_or_else(disabled)
    };
    let binding = scope().await?;
    let store = service.uploads.deepseek();
    let result = tokio::task::spawn_blocking(move || operation(store, binding))
        .await
        .map_err(|_| error(StatusCode::SERVICE_UNAVAILABLE, "暂时无法读取附件"))?;
    if scope().await? != binding {
        return Err(changed());
    }
    result.map_err(|message| error(StatusCode::BAD_REQUEST, &message))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct CatalogQuery {
    session_id: String,
    section: Option<String>,
    #[serde(default, rename = "refresh")]
    _refresh: bool,
}

async fn catalog(
    State(service): State<Shared>,
    headers: HeaderMap,
    Query(query): Query<CatalogQuery>,
) -> Result<Json<Value>, Response> {
    let id = query.session_id;
    if !valid_id(&id) {
        return Err(error(StatusCode::BAD_REQUEST, "Harness 模型目录参数无效"));
    }
    let read = match query.section.as_deref() {
        None => Read::All,
        Some("models") => Read::Models,
        Some("skills") => Read::Skills,
        Some("plugins") => Read::Plugins,
        _ => return Err(error(StatusCode::BAD_REQUEST, "Harness 目录参数无效")),
    };
    attached_read(service, headers, id, read).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct SessionQuery {
    session_id: String,
}

async fn session_read(
    State(service): State<Shared>,
    Extension(read): Extension<Read>,
    headers: HeaderMap,
    Query(query): Query<SessionQuery>,
) -> Result<Json<Value>, Response> {
    if !valid_id(&query.session_id) {
        return Err(error(StatusCode::BAD_REQUEST, "Harness 会话无效"));
    }
    attached_read(service, headers, query.session_id, read).await
}

#[derive(Clone, Copy)]
enum Read {
    All,
    Models,
    Skills,
    Plugins,
    Tasks,
    Permissions,
}

async fn attached_read(
    service: Shared,
    headers: HeaderMap,
    id: String,
    read: Read,
) -> Result<Json<Value>, Response> {
    let login = service.auth.session_owner(&headers).ok_or_else(disabled)?;
    let entry = service
        .deepseek
        .current()
        .filter(|_| service.local_management)
        .ok_or_else(disabled)?;
    let expected = service
        .deepseek_controls
        .attached(&login, entry.generation, &id)
        .ok_or_else(disabled)?;
    let _selection = service.deepseek_controls.selection.read().await;
    let started = Instant::now();
    let (plugin, state) = service
        .deepseek
        .read_waiting(entry.generation, observe(&id))
        .await
        .map_err(|_| changed())?;
    if !service.auth.active_owner(&login)
        || !service.deepseek.active(entry.generation)
        || service
            .deepseek_controls
            .binding(&login, entry.generation, &id, &state, started)
            != Some(expected)
    {
        return Err(disabled());
    }
    if matches!(read, Read::Models) || (matches!(read, Read::All) && !state.supports_skills()) {
        return state
            .can_choose_model
            .then(|| Json(state.catalog()))
            .ok_or_else(disabled);
    }

    // Native catalogs include a second full observation. Give it
    // its own bounded read, checking the exact endpoint across the queue wait.
    let authorized = {
        let service = service.clone();
        move || {
            service.auth.active_owner(&login)
                && service.deepseek.active(entry.generation)
                && service
                    .deepseek_controls
                    .attached(&login, entry.generation, &id)
                    == Some(expected)
        }
    };
    let before_read = authorized.clone();
    let data = service
        .deepseek
        .read_waiting(entry.generation, move |current| {
            if current != plugin || !before_read() {
                return Err(super::Failure::Disabled);
            }
            let result = match read {
                Read::Tasks => plugin_read(state.tasks(&current)),
                Read::Permissions => plugin_read(state.permissions(&current)),
                Read::All | Read::Skills | Read::Plugins => plugin_read(state.skills(
                    &current,
                    !matches!(read, Read::Skills),
                    matches!(read, Read::All),
                )),
                Read::Models => unreachable!(),
            };
            result.map_err(|_| super::Failure::Changed)
        })
        .await
        .map_err(|reason| match reason {
            super::Failure::Disabled => disabled(),
            _ => changed(),
        })?;
    authorized().then_some(Json(data)).ok_or_else(disabled)
}

#[derive(Clone, Copy)]
enum Action {
    Resume,
    Archive,
    Send,
    Compact,
    StopTask,
    Rename,
    Goal,
    Settings,
    Access,
    Stop,
    Respond,
}

pub(in crate::api) fn routes() -> Router<Shared> {
    let mut router = Router::new()
        .merge(super::creation::routes())
        .route("/api/desktop-sessions/deepseek/fork", post(fork::create))
        .route("/api/desktop-sessions/deepseek/catalog", get(catalog))
        .route(
            "/api/desktop-sessions/deepseek/tasks",
            get(session_read).layer(Extension(Read::Tasks)),
        )
        .route(
            "/api/desktop-sessions/deepseek/access",
            get(session_read).layer(Extension(Read::Permissions)),
        )
        .route(
            "/api/desktop-sessions/deepseek/prediction",
            post(prediction::generate),
        );
    for (path, action) in [
        ("resume", Action::Resume),
        ("send", Action::Send),
        ("compact", Action::Compact),
        ("stop-task", Action::StopTask),
        ("rename", Action::Rename),
        ("archive", Action::Archive),
        ("goal", Action::Goal),
        ("settings", Action::Settings),
        ("access", Action::Access),
        ("stop", Action::Stop),
        ("respond", Action::Respond),
    ] {
        router = router.route(
            &format!("/api/desktop-sessions/deepseek/{path}"),
            post(execute).layer(Extension(action)),
        );
    }
    router
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Request {
    id: Uuid,
    session_id: String,
    expected_state: String,
    text: Option<String>,
    title: Option<String>,
    archived: Option<bool>,
    disconnect: Option<bool>,
    task_id: Option<Uuid>,
    mode: Option<String>,
    access_revision: Option<String>,
    confirmed: Option<bool>,
    work_mode: Option<String>,
    operation: Option<String>,
    expected: Option<ExpectedGoal>,
    status: Option<String>,
    objective: Option<String>,
    ui_locale: Option<String>,
    attachments: Option<Vec<String>>,
    plugins: Option<Vec<String>>,
    references: Option<Vec<ReferenceInput>>,
    model: Option<String>,
    effort: Option<String>,
    manual_model: Option<bool>,
    manual_effort: Option<bool>,
    model_catalog_identity: Option<String>,
    request_id: Option<Uuid>,
    decision: Option<String>,
    answers: Option<BTreeMap<String, Answer>>,
}

impl Request {
    fn goal_change(&mut self) -> Option<GoalChange> {
        if self
            .ui_locale
            .take()
            .is_some_and(|locale| locale.len() > 32)
        {
            return None;
        }
        let expected = self.expected.take()?;
        match (
            self.operation.take()?.as_str(),
            self.status.take().as_deref(),
            self.objective.take(),
        ) {
            ("pause", Some("paused"), None) => Some(GoalChange::Pause { expected }),
            ("resume", Some("active"), None) => Some(GoalChange::Resume { expected }),
            ("edit", None, Some(objective)) => Some(GoalChange::Edit {
                expected,
                objective,
            }),
            ("clear", None, None) => Some(GoalChange::Clear { expected }),
            _ => None,
        }
    }

    fn operation(&mut self, action: Action) -> Option<Operation> {
        let operation = match action {
            Action::Resume => Operation::Resume,
            Action::Rename => Operation::Rename(self.title.take()?),
            Action::Archive => {
                let archived = self.archived.take()?;
                if self.disconnect.take().unwrap_or_default() != archived {
                    return None;
                }
                Operation::Archive { archived }
            }
            Action::Compact => Operation::Compact,
            Action::StopTask => Operation::StopTask(self.task_id.take()?),
            Action::Stop => Operation::Stop,
            Action::Goal => Operation::Goal(self.goal_change()?),
            Action::Access => Operation::Access {
                mode: self.mode.take()?,
                revision: self.access_revision.take()?,
                confirmed: self.confirmed.take().unwrap_or_default(),
            },
            Action::Settings => Operation::Settings(Selection {
                model: self.model.take()?,
                effort: self.effort.take(),
                manual_model: self.manual_model.take().unwrap_or_default(),
                manual_effort: self.manual_effort.take().unwrap_or_default(),
                model_catalog_identity: self.model_catalog_identity.take()?,
            }),
            Action::Send => {
                let text = self.text.take()?;
                let references = self.references.take().unwrap_or_default();
                let skills = self.plugins.take().unwrap_or_default();
                let count = self.attachments.as_ref().map_or(0, Vec::len) + references.len();
                if self.mode.take()?.as_str() != "send"
                    || count > MAX_FILES
                    || skills.len() > 8
                    || (text.trim().is_empty() && count == 0)
                    || text.chars().count() > 100_000
                    || text.contains('\0')
                {
                    return None;
                }
                let work_mode = self.work_mode.take();
                if work_mode.as_deref() == Some("goal") && count == 0 && skills.is_empty() {
                    Operation::Goal(GoalChange::Set { objective: text })
                } else {
                    let mode = match work_mode.as_deref() {
                        Some("plan") => Some(Mode::Plan),
                        Some("default") => Some(Mode::Default),
                        None => None,
                        _ => return None,
                    };
                    Operation::Send(Message::new(text, references, mode, skills))
                }
            }
            Action::Respond => {
                let accept = match self.decision.take()?.as_str() {
                    "accept" => true,
                    "decline" => false,
                    _ => return None,
                };
                Operation::Respond {
                    request: self.request_id.take()?,
                    accept,
                    answers: self.answers.take().unwrap_or_default(),
                }
            }
        };
        if self.text.is_some()
            || self.title.is_some()
            || self.archived.is_some()
            || self.disconnect.is_some()
            || self.task_id.is_some()
            || self.model.is_some()
            || self.effort.is_some()
            || self.manual_model.is_some()
            || self.manual_effort.is_some()
            || self.model_catalog_identity.is_some()
            || self.mode.is_some()
            || self.access_revision.is_some()
            || self.confirmed.is_some()
            || self.work_mode.is_some()
            || self.operation.is_some()
            || self.expected.is_some()
            || self.status.is_some()
            || self.objective.is_some()
            || self.ui_locale.is_some()
            || self.references.is_some()
            || self.plugins.is_some()
            || (self.attachments.is_some() && !matches!(action, Action::Send))
            || self.request_id.is_some()
            || self.decision.is_some()
            || self.answers.is_some()
        {
            return None;
        }
        Some(operation)
    }
}

fn changed() -> Response {
    error(StatusCode::CONFLICT, "Harness 接入或任务已变化，请刷新聊天")
}

fn unknown() -> Response {
    (
        StatusCode::CONFLICT,
        Json(json!({"status":"unknown","error":"结果待核对，请在原客户端检查"})),
    )
        .into_response()
}

async fn execute(
    State(service): State<Shared>,
    Extension(action): Extension<Action>,
    headers: HeaderMap,
    RawQuery(query): RawQuery,
    Json(mut input): Json<Request>,
) -> Response {
    let invalid = || error(StatusCode::BAD_REQUEST, "Harness 操作参数无效");
    if query.is_some_and(|q| !q.is_empty()) || input.id.is_nil() || !valid_id(&input.session_id) {
        return invalid();
    }
    let Some(mut operation) = input.operation(action) else {
        return invalid();
    };
    let id = input.id;
    let session = input.session_id;
    let Some(entry) = service
        .deepseek
        .current()
        .filter(|_| service.local_management)
    else {
        return disabled();
    };
    let Some(login) = service.auth.session_owner(&headers) else {
        return disabled();
    };
    let generation = entry.generation;
    let controls = &service.deepseek_controls;
    let Ok(_guard) = controls.dispatch.try_lock() else {
        return changed();
    };
    let resume = matches!(operation, Operation::Resume);
    let archive = match &operation {
        Operation::Archive { archived } => Some(*archived),
        _ => None,
    };
    let restore = archive == Some(false);
    let expected = controls.attached(&login, generation, &session);
    if !resume && !restore && expected.is_none() {
        return changed();
    }
    let _selection = if matches!(action, Action::Settings | Action::Access | Action::Archive) {
        Some(controls.selection.write().await)
    } else {
        None
    };
    let started = Instant::now();
    let Ok((plugin, state)) = service
        .deepseek
        .read_waiting(generation, observe(&session))
        .await
    else {
        return changed();
    };
    let binding = controls.binding(&login, generation, &session, &state, started);
    let active_login = || {
        service.deepseek.active(generation)
            && service.auth.session_owner(&headers).as_ref() == Some(&login)
    };
    let authorized = || {
        active_login() && controls.binding(&login, generation, &session, &state, started) == binding
    };
    if state.archived != restore
        || (!resume && !restore && binding != expected)
        || (resume || restore) != binding.is_none()
        || !authorized()
        || revision(&login, generation, binding, &state) != input.expected_state
    {
        return changed();
    }
    let accepted = |status: &str| {
        if let Some(archived) = archive {
            return Json(json!({"status":"confirmed","archived":archived,"id":id})).into_response();
        }
        if matches!(action, Action::Rename) {
            return Json(json!({"status":"confirmed","scope":"native","id":id})).into_response();
        }
        Json(json!({"status":status,"id":id})).into_response()
    };
    // An existing native agent only needs the explicit local binding. Never
    // resolve it again just because its history was opened in another tab.
    if resume && state.ready {
        controls.attach(login, generation, session, &state);
        return accepted("ready");
    }
    let binding_id = binding.unwrap_or_default();
    let mut _permit = None;
    if let Some(ids) = input.attachments.filter(|ids| !ids.is_empty()) {
        let Operation::Send(mut message) = operation else {
            return invalid();
        };
        if !state.can_send || !state.supports_images {
            return changed();
        }
        let Ok(permit) = service.download_slots.try_acquire() else {
            return error(
                StatusCode::TOO_MANY_REQUESTS,
                "同时处理的附件过多，请稍后重试",
            );
        };
        _permit = Some(permit);
        let store = service.uploads.deepseek();
        let loaded = tokio::task::spawn_blocking(move || {
            store.resolve_with(binding_id, &ids, |file, bytes| {
                message.inline_image(file, bytes);
                Ok(())
            })?;
            Ok::<_, String>(message)
        })
        .await;
        operation = match loaded {
            Ok(Ok(message)) if authorized() => Operation::Send(message),
            Ok(Err(message)) => return error(StatusCode::BAD_REQUEST, &message),
            _ => return changed(),
        };
    }
    let Ok(target) = state.target(binding_id, &operation) else {
        return changed();
    };
    let selection = match &operation {
        Operation::Settings(value) => Some(value.clone()),
        _ => None,
    };
    let permission = match &operation {
        Operation::Access { mode, .. } => Some(mode.clone()),
        _ => None,
    };
    let goal = match &operation {
        Operation::Goal(value) => Some(value.clone()),
        _ => None,
    };
    let title = match &operation {
        Operation::Rename(value) => Some(value.clone()),
        _ => None,
    };
    let intent: [u8; 32] =
        Sha256::digest(serde_json::to_vec(&(input.expected_state, &operation)).unwrap()).into();
    let journal = service.receipts.clone();
    match tokio::task::spawn_blocking(move || journal.reserve_native_step(id, target, intent)).await
    {
        Ok(Ok(None)) => {}
        Ok(Ok(Some(true))) if !resume && authorized() => return accepted("accepted"),
        Ok(Ok(Some(_))) => return unknown(),
        _ => return changed(),
    }
    // prepare reads the same account catalog as the initial observation.
    let prepared = tokio::time::timeout(
        super::PLUGIN_READ_TIMEOUT,
        state.prepare(&plugin, binding_id, id, operation),
    )
    .await;
    let prepared = match prepared {
        Ok(Ok(write)) if authorized() => write,
        _ => {
            let journal = service.receipts.clone();
            let _ = tokio::task::spawn_blocking(move || {
                journal.cancel_prepared_native_step(id, target, intent)
            })
            .await;
            return changed();
        }
    };
    // Native stop may release this agent even when the archive reply is lost.
    // Retire all old bindings while dispatch and selection are exclusive.
    if archive.is_some() {
        controls.detach_session(generation, &session);
    }
    let still_authorized = || {
        if archive.is_some() {
            active_login()
        } else {
            authorized()
        }
    };
    let Ok(status) = prepared.dispatch(still_authorized).await else {
        return unknown();
    };
    if !still_authorized() {
        return unknown();
    }
    let mut selected_owner = None;
    if resume
        || selection.is_some()
        || permission.is_some()
        || goal.is_some()
        || title.is_some()
        || archive.is_some()
    {
        let Ok((_, after)) = service
            .deepseek
            .read_waiting(generation, observe(&session))
            .await
        else {
            return unknown();
        };
        if !still_authorized() || (archive.is_none() && !after.ready) {
            return unknown();
        }
        if let Some(archived) = archive {
            if !after.confirms_archive(&state, archived) {
                return unknown();
            }
        } else if let Some(requested) = &selection {
            if !after.confirms(&state, requested) {
                return unknown();
            }
            selected_owner = Some(after.owner);
        } else if let Some(mode) = &permission {
            if !after.confirms_permission(&state, mode) {
                return unknown();
            }
            selected_owner = Some(after.owner);
        } else if let Some(change) = &goal {
            if !after.confirms_goal(&state, change) {
                return unknown();
            }
        } else if let Some(title) = &title {
            if !after.confirms_title(&state, title) {
                return unknown();
            }
        } else if after.owner != state.owner {
            return unknown();
        }
    }
    let journal = service.receipts.clone();
    if !matches!(
        tokio::task::spawn_blocking(move || {
            if selected_owner.is_some() || goal.is_some() || title.is_some() || archive.is_some() {
                journal.finish_native_setting(id, target, intent)
            } else {
                journal.finish_native_step(id, target, intent)
            }
        })
        .await,
        Ok(Ok(()))
    ) || !still_authorized()
    {
        return unknown();
    }
    if resume {
        controls.attach(login, generation, session, &state);
    }
    if let Some(owner) = selected_owner
        && !controls.confirm_selection(binding_id, owner)
    {
        return unknown();
    }
    service.updates.clients_changed();
    accepted(status)
}
