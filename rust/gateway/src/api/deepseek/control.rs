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
    deepseek::{Answer, ControlState, Message, Operation, Selection},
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
    // Disabling the one registered profile drains the native dispatch first.
    pub(crate) dispatch: tokio::sync::Mutex<()>,
    // A reader must not revoke the old owner between selectModel and the
    // confirmed local binding update. Other native commands stay independent.
    selection: tokio::sync::RwLock<()>,
}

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
    if !service.local_management || meta["archived"] != false {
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
    if !valid_id(&id) || !matches!(query.section.as_deref(), None | Some("models")) {
        return Err(error(StatusCode::BAD_REQUEST, "Harness 模型目录参数无效"));
    }
    let login = service.auth.session_owner(&headers).ok_or_else(disabled)?;
    let entry = service
        .deepseek
        .current()
        .filter(|_| service.local_management)
        .ok_or_else(disabled)?;
    let _selection = service.deepseek_controls.selection.read().await;
    let started = Instant::now();
    let (_, state) = service
        .deepseek
        .read_waiting(entry.generation, observe(&id))
        .await
        .map_err(|_| changed())?;
    if !state.can_choose_model
        || !service.auth.active_owner(&login)
        || !service.deepseek.active(entry.generation)
        || service
            .deepseek_controls
            .binding(&login, entry.generation, &id, &state, started)
            .is_none()
    {
        return Err(disabled());
    }
    Ok(Json(state.catalog()))
}

#[derive(Clone, Copy)]
enum Action {
    Resume,
    Send,
    Settings,
    Stop,
    Respond,
}

pub(in crate::api) fn routes() -> Router<Shared> {
    let mut router = Router::new().route("/api/desktop-sessions/deepseek/catalog", get(catalog));
    for (path, action) in [
        ("resume", Action::Resume),
        ("send", Action::Send),
        ("settings", Action::Settings),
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
    mode: Option<String>,
    attachments: Option<Vec<String>>,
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
    fn operation(&mut self, action: Action) -> Option<Operation> {
        let operation = match action {
            Action::Resume => Operation::Resume,
            Action::Stop => Operation::Stop,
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
                let count = self.attachments.as_ref().map_or(0, Vec::len) + references.len();
                if self.mode.take()?.as_str() != "send"
                    || count > MAX_FILES
                    || (text.trim().is_empty() && count == 0)
                    || text.chars().count() > 100_000
                    || text.contains('\0')
                {
                    return None;
                }
                Operation::Send(Message::new(text, references))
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
            || self.model.is_some()
            || self.effort.is_some()
            || self.manual_model.is_some()
            || self.manual_effort.is_some()
            || self.model_catalog_identity.is_some()
            || self.mode.is_some()
            || self.references.is_some()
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
    let _selection = if matches!(action, Action::Settings) {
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
    let resume = matches!(operation, Operation::Resume);
    let authorized = || {
        service.deepseek.active(generation)
            && service.auth.session_owner(&headers).as_ref() == Some(&login)
            && controls.binding(&login, generation, &session, &state, started) == binding
    };
    if resume != binding.is_none()
        || !authorized()
        || revision(&login, generation, binding, &state) != input.expected_state
    {
        return changed();
    }
    let accepted = |status: &str| Json(json!({"status":status,"id":id})).into_response();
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
                message.inline_image(file, bytes)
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
    let prepared = tokio::time::timeout(
        Duration::from_secs(5),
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
    let Ok(status) = prepared.dispatch().await else {
        return unknown();
    };
    if !authorized() {
        return unknown();
    }
    let mut selected_owner = None;
    if resume || selection.is_some() {
        let Ok((_, after)) = service
            .deepseek
            .read_waiting(generation, observe(&session))
            .await
        else {
            return unknown();
        };
        if !after.ready || !authorized() {
            return unknown();
        }
        if let Some(requested) = &selection {
            if !after.confirms(&state, requested) {
                return unknown();
            }
            selected_owner = Some(after.owner);
        } else if after.owner != state.owner {
            return unknown();
        }
    }
    let journal = service.receipts.clone();
    if !matches!(
        tokio::task::spawn_blocking(move || {
            if selected_owner.is_some() {
                journal.finish_native_setting(id, target, intent)
            } else {
                journal.finish_native_step(id, target, intent)
            }
        })
        .await,
        Ok(Ok(()))
    ) || !authorized()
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
