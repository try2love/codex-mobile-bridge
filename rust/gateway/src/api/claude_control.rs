//! Only the Linux service operator can opt the loopback workbench into native
//! control. Reading a saved transcript (including over SSH) never starts a CLI.
use super::{Gateway, Shared, error};
use axum::{
    Extension, Json, Router,
    extract::{RawQuery, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::post,
};
use bridge_providers::{
    ClaudeApprovalResponse, ClaudeCliRuntime, ClaudeControlSnapshot, ClaudeRuntimeStatus as Status,
};
use bridge_storage::ClaudeOperationReceipt as Receipt;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::{collections::HashMap, sync::Arc, time::Duration};
use tokio::sync::{Mutex, RwLock, broadcast};
use uuid::Uuid;

mod creation;

#[derive(Default)]
pub(crate) struct Controls {
    enabled: bool,
    sessions: RwLock<HashMap<Uuid, Owner>>,
    dispatch: Mutex<()>,
}

#[derive(Clone)]
struct Owner {
    login: String,
    scope: [u8; 32],
    runtime: Arc<ClaudeCliRuntime>,
    last_send: Option<Uuid>,
}

impl Controls {
    pub(super) fn available(&self, service: &Gateway) -> bool {
        service.local_management && self.enabled && !service.shutdown.is_cancelled()
    }

    #[cfg(test)]
    pub(super) fn enable_for_test(&mut self) {
        self.enabled = true;
    }

    pub(crate) fn from_environment() -> Self {
        Self {
            enabled: cfg!(target_os = "linux")
                && std::env::var("CMB_CLAUDE_CLI_CONTROL").as_deref() == Ok("1"),
            ..Self::default()
        }
    }

    pub(crate) async fn shutdown(&self) {
        let _dispatch = self.dispatch.lock().await;
        let owners = std::mem::take(&mut *self.sessions.write().await);
        futures_util::future::join_all(owners.into_values().map(close)).await;
    }
}

async fn close(owner: Owner) {
    let _ = ClaudeCliRuntime::close_shared(owner.runtime).await;
}

fn allowed(service: &Gateway, login: &str) -> bool {
    service.claude_controls.available(service) && service.auth.active_owner(login)
}

fn digest(input: impl Serialize) -> [u8; 32] {
    Sha256::digest(serde_json::to_vec(&input).expect("Claude control identity is JSON")).into()
}

struct View {
    snapshot: ClaudeControlSnapshot,
    owner: Option<Owner>,
    revision: String,
    status: Option<Status>,
}

async fn view(service: &Gateway, login: &str, id: &str, native: Uuid) -> Option<View> {
    let owner = service
        .claude_controls
        .sessions
        .read()
        .await
        .get(&native)
        .cloned();
    if owner.as_ref().is_some_and(|live| live.login != login) {
        return None;
    }
    let store = service.claude.clone();
    let selected = id.to_owned();
    let snapshot = tokio::task::spawn_blocking(move || store.control_snapshot(&selected))
        .await
        .ok()?
        .ok()?;
    if !allowed(service, login)
        || owner
            .as_ref()
            .is_some_and(|live| live.scope != snapshot.scope)
    {
        return None;
    }
    let status = owner.as_ref().map(|live| live.runtime.status());
    // An old Stop must not hit a new turn on the same long-lived CLI. The
    // transcript itself can grow while an approval or an interrupt is pending.
    let binding = owner
        .as_ref()
        .map(|live| (live.runtime.owner_generation(), live.last_send));
    let history = owner.is_none().then(|| snapshot.guard());
    let revision = hex::encode(digest((
        service.instance,
        login,
        id,
        snapshot.scope,
        history,
        binding,
        status,
    )));
    Some(View {
        snapshot,
        owner,
        revision,
        status,
    })
}

pub(super) async fn decorate(
    service: &Gateway,
    login: &str,
    id: &str,
    guard: &str,
    meta: &mut Value,
) {
    if !allowed(service, login) || meta["archived"] != false || meta["archiveIncomplete"] == true {
        return;
    }
    let Some(native) = service.claude.session_uuid(id) else {
        return;
    };
    let Some(view) = view(service, login, id, native).await else {
        return;
    };
    if guard != view.snapshot.guard() {
        return;
    }
    meta["controlRevision"] = json!(view.revision);
    meta["draftAccountIdentity"] = json!(hex::encode(view.snapshot.scope));
    meta["readOnly"] = json!(true);
    let Some(live) = view.owner else {
        meta["connectionState"] = json!("detached");
        meta["capabilities"]["resume"] = json!(true);
        meta["access"]["canReconnect"] = json!(true);
        return;
    };
    let Some(status) = view.status else { return };
    let state = match status {
        Status::Idle => "ready",
        Status::Running => "active",
        Status::ApprovalRequired => "awaiting",
        _ => return,
    };
    if status == Status::ApprovalRequired {
        let runtime = live.runtime;
        let Ok(Ok(requests)) = tokio::time::timeout(
            Duration::from_secs(3),
            runtime.approvals(runtime.owner_generation()),
        )
        .await
        else {
            return;
        };
        if runtime.status() != status || !allowed(service, login) {
            return;
        }
        meta["access"]["canApprove"] = json!(!requests.is_empty());
        meta["capabilities"]["approve"] = json!(!requests.is_empty());
        meta["requests"] = json!(requests);
    }
    let idle = status == Status::Idle;
    meta["connectionState"] = json!(state);
    meta["controlScope"] = json!("session");
    meta["runtimeKnown"] = json!(true);
    meta["connected"] = json!(true);
    meta["readOnly"] = json!(false);
    meta["status"] = json!(if idle { "idle" } else { "active" });
    meta["access"]["readOnly"] = json!(false);
    meta["access"]["canSend"] = json!(idle);
    meta["access"]["canInterrupt"] = json!(!idle);
    meta["capabilities"]["send"] = json!(idle);
    meta["capabilities"]["stop"] = json!(!idle);
    meta["capabilities"]["interrupt"] = json!(!idle);
}

pub(super) fn routes() -> Router<Shared> {
    let mut router = creation::routes();
    for action in ["resume", "send", "respond", "stop"] {
        router = router.route(
            &format!("/api/desktop-sessions/claude/{action}"),
            post(execute).layer(Extension(action)),
        );
    }
    router
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Request {
    id: Uuid,
    session_id: String,
    expected_state: String,
    #[serde(flatten)]
    fields: Map<String, Value>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Message {
    text: String,
    mode: String,
}

enum Action {
    Resume,
    Send(String),
    Respond(ClaudeApprovalResponse),
    Stop,
}

fn parse(action: &str, mut fields: Map<String, Value>) -> Option<Action> {
    match action {
        "resume" if fields.is_empty() => Some(Action::Resume),
        "stop" if fields.is_empty() => Some(Action::Stop),
        "send" => {
            let Message { text, mode } = serde_json::from_value(Value::Object(fields)).ok()?;
            (mode == "send"
                && !text.trim().is_empty()
                && text.chars().count() <= 20_000
                && !text.contains('\0'))
            .then_some(Action::Send(text))
        }
        "respond" => {
            // The original workbench submits an empty answers object for
            // ordinary tool approvals. The native protocol expects no answers.
            if fields.get("decision").and_then(Value::as_str) == Some("accept")
                && fields
                    .get("answers")
                    .is_some_and(|value| value.as_object().is_some_and(Map::is_empty))
            {
                fields.remove("answers");
            }
            let response: ClaudeApprovalResponse =
                serde_json::from_value(Value::Object(fields)).ok()?;
            (serde_json::to_vec(&response).ok()?.len() <= 128 * 1024)
                .then_some(Action::Respond(response))
        }
        _ => None,
    }
}

async fn execute(
    State(service): State<Shared>,
    Extension(kind): Extension<&'static str>,
    RawQuery(query): RawQuery,
    headers: HeaderMap,
    Json(request): Json<Request>,
) -> Response {
    let Some(login) = service.auth.session_owner(&headers) else {
        return error(StatusCode::UNAUTHORIZED, "请登录");
    };
    if !allowed(&service, &login) {
        return error(StatusCode::FORBIDDEN, "此入口仅支持读取 Claude 保存历史");
    }
    let Some(native) = service.claude.session_uuid(&request.session_id) else {
        return error(StatusCode::FORBIDDEN, "仅支持当前本机 Claude CLI 会话");
    };
    let invalid = || error(StatusCode::BAD_REQUEST, "Claude 操作参数无效");
    let op = request.id;
    if query.is_some()
        || op.is_nil()
        || request.expected_state.len() != 64
        || !request
            .expected_state
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit())
    {
        return invalid();
    }
    let fingerprint = digest((
        "local-claude",
        &login,
        &request.session_id,
        kind,
        &request.expected_state,
        &request.fields,
    ));
    let Some(action) = parse(kind, request.fields) else {
        return invalid();
    };
    let _dispatch = service.claude_controls.dispatch.lock().await;
    if !allowed(&service, &login) {
        return error(StatusCode::UNAUTHORIZED, "请重新登录");
    }
    let receipts = service.receipts.clone();
    let reservation = tokio::task::spawn_blocking(move || {
        receipts.reserve_claude_operation(native, op, kind, fingerprint)
    })
    .await;
    let result = |status, replayed| {
        Json(json!({"id":op,"status":status,"replayed":replayed})).into_response()
    };
    match reservation {
        Ok(Ok(Receipt::Reserved)) => {}
        Ok(Ok(Receipt::Accepted)) => return result("accepted", true),
        Ok(Ok(Receipt::Rejected)) => return result("blocked", true),
        Ok(Ok(Receipt::Unknown)) => return result("unknown", false),
        _ => {
            return error(
                StatusCode::CONFLICT,
                "无法确认 Claude 操作回执，请核对原会话",
            );
        }
    }
    let outcome = match view(&service, &login, &request.session_id, native).await {
        Some(current) if current.revision == request.expected_state => {
            dispatch(&service, login, native, current, op, action).await
        }
        _ => Receipt::Rejected,
    };
    if outcome == Receipt::Unknown {
        return result("unknown", false);
    }
    let receipts = service.receipts.clone();
    let saved = tokio::task::spawn_blocking(move || {
        receipts.finish_claude_operation(native, op, kind, fingerprint, outcome)
    })
    .await;
    if !matches!(saved, Ok(Ok(()))) {
        return result("unknown", false);
    }
    if outcome == Receipt::Accepted {
        result("accepted", false)
    } else {
        result("blocked", false)
    }
}

async fn dispatch(
    service: &Shared,
    login: String,
    native: Uuid,
    view: View,
    op: Uuid,
    action: Action,
) -> Receipt {
    let Some(owner) = view.owner else {
        if !matches!(action, Action::Resume) {
            return Receipt::Rejected;
        }
        return resume(service, login, native, view.snapshot).await;
    };
    let runtime = owner.runtime;
    if view.status != Some(runtime.status()) || !allowed(service, &login) {
        return Receipt::Rejected;
    }
    let generation = runtime.owner_generation();
    let result = match action {
        Action::Send(text) if runtime.status() == Status::Idle => {
            let mut sessions = service.claude_controls.sessions.write().await;
            let Some(entry) = sessions.get_mut(&native) else {
                return Receipt::Rejected;
            };
            entry.last_send = Some(op);
            drop(sessions);
            runtime.send_text(generation, op, &text).await.map(|_| true)
        }
        Action::Stop if matches!(runtime.status(), Status::Running | Status::ApprovalRequired) => {
            runtime.interrupt(generation, op).await.map(|_| true)
        }
        Action::Respond(response) if runtime.status() == Status::ApprovalRequired => {
            runtime.respond(generation, op, response).await
        }
        _ => return Receipt::Rejected,
    };
    match result {
        Ok(true) => Receipt::Accepted,
        Ok(false) => Receipt::Rejected,
        Err(_) => Receipt::Unknown,
    }
}

async fn resume(
    service: &Shared,
    login: String,
    native: Uuid,
    snapshot: ClaudeControlSnapshot,
) -> Receipt {
    let controls = &service.claude_controls;
    if controls.sessions.read().await.len() >= 32 {
        return Receipt::Rejected;
    }
    let store = service.claude.clone();
    let scope = snapshot.scope;
    let Ok(Ok(target)) = tokio::task::spawn_blocking(move || snapshot.verify(&store)).await else {
        return Receipt::Rejected;
    };
    if !allowed(service, &login) {
        return Receipt::Rejected;
    }
    let Ok(mut runtime) = ClaudeCliRuntime::launch(target).await else {
        return Receipt::Rejected;
    };
    if !allowed(service, &login) || runtime.session_id() != native {
        let _ = runtime.close().await;
        return Receipt::Rejected;
    }
    attach(
        service,
        Owner {
            login,
            scope,
            runtime: Arc::new(runtime),
            last_send: None,
        },
    )
    .await;
    Receipt::Accepted
}

// The caller holds the dispatch lock through registration and first dispatch.
async fn attach(service: &Shared, owner: Owner) {
    let native = owner.runtime.session_id();
    let login = owner.login.clone();
    let generation = owner.runtime.owner_generation();
    let mut events = owner.runtime.subscribe();
    service
        .claude_controls
        .sessions
        .write()
        .await
        .insert(native, owner);
    service.updates.invalidate_claude(native, &login);
    let weak = Arc::downgrade(service);
    let shutdown = service.shutdown.clone();
    tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = shutdown.cancelled() => break,
                _ = tokio::time::sleep(Duration::from_secs(2)) => {},
                event = events.recv() => {
                    if matches!(event, Err(broadcast::error::RecvError::Closed)) { break; }
                    let Some(service) = weak.upgrade() else { return };
                    service.updates.invalidate_claude(native, &login);
                }
            }
            let Some(service) = weak.upgrade() else {
                return;
            };
            let sessions = service.claude_controls.sessions.read().await;
            let Some(live) = sessions.get(&native) else {
                return;
            };
            if live.runtime.owner_generation() != generation {
                return;
            }
            if !allowed(&service, &login)
                || matches!(live.runtime.status(), Status::Exited | Status::Failed)
            {
                break;
            }
        }
        let Some(service) = weak.upgrade() else {
            return;
        };
        let controls = &service.claude_controls;
        let _dispatch = controls.dispatch.lock().await;
        let owner = controls.sessions.read().await.get(&native).cloned();
        if let Some(owner) = owner.filter(|owner| owner.runtime.owner_generation() == generation) {
            // Keep the old login bound until the final transcript append and
            // registry cleanup. The dispatch lock excludes a replacement.
            close(owner).await;
            controls.sessions.write().await.remove(&native);
            service.updates.invalidate_claude(native, &login);
        }
    });
}
