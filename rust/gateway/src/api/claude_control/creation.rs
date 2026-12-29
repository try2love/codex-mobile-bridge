//! A Gateway login can choose a known local project, never a process or path.
use super::{
    Gateway, Owner, Shared, allowed, attach, attachments::DeliveryDirectory, digest, error,
};
use anyhow::{Context, Result, ensure};
use axum::{
    Json, Router,
    extract::{Query, RawQuery, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use bridge_app::{DispatchFailure, normalization::validate_claude_creation_model};
use bridge_domain::CreationSelection;
use bridge_providers::{
    ClaudeCliRuntime, ClaudeCreateTarget, ClaudeLaunchModel, ClaudeModelCatalog,
};
use bridge_storage::CreationReservation;
use serde::Deserialize;
use serde_json::json;
use std::{path::PathBuf, sync::Arc};
use tokio::task::spawn_blocking;
use uuid::Uuid;

pub(super) fn routes() -> Router<Shared> {
    Router::new()
        .route("/api/desktop-sessions/claude/projects", get(projects))
        .route("/api/desktop-sessions/claude/create-models", get(models))
        .route("/api/desktop-sessions/claude/create", post(create))
}

fn login(service: &Gateway, headers: &HeaderMap) -> Option<String> {
    service
        .auth
        .session_owner(headers)
        .filter(|owner| allowed(service, owner))
}

fn denied() -> Response {
    error(
        StatusCode::FORBIDDEN,
        "此入口未启用本机 Claude CLI 会话控制",
    )
}

fn unavailable() -> Response {
    error(
        StatusCode::CONFLICT,
        "无法核验 Claude 项目或账号，请刷新项目列表",
    )
}

struct Project {
    key: String,
    cwd: PathBuf,
    identity: String,
}

fn known_projects(service: &Gateway, login: &str) -> Result<Vec<Project>> {
    Ok(service
        .claude
        .known_creation_projects()?
        .into_iter()
        .map(|(cwd, identity)| {
            let key = hex::encode(digest((
                "claude-project-v1",
                service.instance,
                login,
                &cwd,
                &identity,
            )));
            Project { key, cwd, identity }
        })
        .collect())
}

// A project selection immediately triggers a model read. Allow those reads to
// queue briefly behind another tab without increasing the filesystem budget.
async fn read_slot(service: &Gateway) -> Option<tokio::sync::OwnedSemaphorePermit> {
    tokio::time::timeout(
        std::time::Duration::from_secs(3),
        service.creation_slots.clone().acquire_owned(),
    )
    .await
    .ok()?
    .ok()
}

async fn projects(
    State(service): State<Shared>,
    headers: HeaderMap,
    RawQuery(query): RawQuery,
) -> Response {
    let Some(login) = login(&service, &headers) else {
        return denied();
    };
    if query.is_some() {
        return error(StatusCode::BAD_REQUEST, "仅支持本机 Claude CLI 项目");
    }
    let Some(slot) = read_slot(&service).await else {
        return error(StatusCode::TOO_MANY_REQUESTS, "请稍后读取项目");
    };
    let result = spawn_blocking({
        let service = service.clone();
        let login = login.clone();
        move || {
            let _slot = slot;
            known_projects(&service, &login)
        }
    })
    .await;
    let Ok(Ok(rows)) = result else {
        return unavailable();
    };
    if !allowed(&service, &login) {
        return denied();
    }
    let projects: Vec<_> = rows.into_iter().map(|project| {
        let cwd = project.cwd.to_string_lossy();
        let name = project.cwd.file_name().and_then(|s| s.to_str()).unwrap_or(&cwd);
        json!({"key":project.key, "name":name, "cwd":cwd, "environment":"cli", "surface":"cli", "host":"local"})
    }).collect();
    Json(json!({"projects":projects,"environments":[{"key":"cli","name":"Claude Code CLI","surface":"cli","host":"local","createRequiresMessage":true}],"browseDirectories":false,"createModels":true})).into_response()
}

struct Target {
    native: ClaudeCreateTarget,
    scope: [u8; 32],
}

async fn resolve(service: &Shared, login: &str, key: String, id: Uuid) -> Result<Target> {
    ensure!(key.len() == 64 && key.bytes().all(|b| b.is_ascii_hexdigit()));
    let service = service.clone();
    let login = login.to_owned();
    spawn_blocking(move || {
        let project = known_projects(&service, &login)?
            .into_iter()
            .find(|p| p.key == key)
            .context("unknown Claude project")?;
        let native = service.claude.prepare_create_target(id, &project.cwd)?;
        ensure!(native.cwd == project.cwd && native.cwd_identity == project.identity);
        let scope = native.model_scope()?;
        Ok(Target { native, scope })
    })
    .await?
}

async fn catalog(
    service: &Gateway,
    login: &str,
    scope: [u8; 32],
) -> Result<(String, Option<ClaudeModelCatalog>)> {
    let sessions = service.claude_controls.sessions.read().await;
    let mut catalogs = sessions
        .values()
        .filter(|owner| owner.login == login)
        .filter_map(|owner| owner.runtime.creation_catalog(&scope));
    let source = catalogs.next();
    ensure!(
        catalogs.all(|other| Some(other) == source),
        "Claude model catalogs disagree"
    );
    let identity = hex::encode(digest((
        "claude-models-v1",
        service.instance,
        login,
        scope,
        source,
    )));
    Ok((identity, source.cloned()))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct ModelsQuery {
    environment: String,
    project_key: String,
    #[serde(rename = "refresh")]
    _refresh: Option<bool>,
}

async fn models(
    State(service): State<Shared>,
    headers: HeaderMap,
    Query(query): Query<ModelsQuery>,
) -> Response {
    let Some(login) = login(&service, &headers) else {
        return denied();
    };
    if query.environment != "cli" {
        return error(StatusCode::BAD_REQUEST, "Claude 新建模型请求无效");
    }
    let Some(_slot) = read_slot(&service).await else {
        return error(StatusCode::TOO_MANY_REQUESTS, "请稍后读取模型");
    };
    let Ok(target) = resolve(&service, &login, query.project_key, Uuid::new_v4()).await else {
        return unavailable();
    };
    let Ok((identity, source)) = catalog(&service, &login, target.scope).await else {
        return unavailable();
    };
    if !allowed(&service, &login) {
        return denied();
    }
    let state = if source.is_some() {
        "cached"
    } else {
        "unavailable"
    };
    let mut result = match source {
        Some(catalog) => json!(catalog),
        None => {
            json!({"models":[],"capabilities":{"manualModels":true,"manualEffort":true,"effort":false}})
        }
    };
    result["cache"] = json!({"identity":identity, "state":state});
    Json(result).into_response()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CreateRequest {
    id: Uuid,
    #[serde(rename = "sessionId")]
    _session_id: (),
    environment: String,
    project_key: String,
    first_message: String,
    #[serde(flatten)]
    selection: CreationSelection,
}

async fn create(
    State(service): State<Shared>,
    headers: HeaderMap,
    RawQuery(query): RawQuery,
    Json(request): Json<CreateRequest>,
) -> Response {
    let Some(login) = login(&service, &headers) else {
        return denied();
    };
    if query.is_some()
        || request.id.is_nil()
        || request.environment != "cli"
        || bridge_providers::claude_control::validate_text(&request.first_message).is_err()
    {
        return error(StatusCode::BAD_REQUEST, "Claude 新建聊天请求无效");
    }
    let Ok(slot) = service.creation_slots.clone().try_acquire_owned() else {
        return error(StatusCode::TOO_MANY_REQUESTS, "请稍后核对新建结果");
    };
    // A disconnected browser must not cancel the receipt after a user frame
    // crossed the pipe. The worker still rechecks authorization before writing.
    let result = tokio::spawn({
        let service = service.clone();
        let login = login.clone();
        async move {
            let _slot = slot;
            create_once(&service, &login, request).await
        }
    })
    .await;
    if !allowed(&service, &login) {
        return denied();
    }
    result.unwrap_or_else(|_| error(StatusCode::CONFLICT, "请核对 Claude 新建聊天结果"))
}

async fn start(
    service: &Gateway,
    login: &str,
    target: &Target,
    selection: CreationSelection,
) -> Result<(ClaudeCliRuntime, [u8; 32], Arc<DeliveryDirectory>)> {
    let sessions = service.claude_controls.sessions.read().await;
    ensure!(sessions.len() < 32 && !sessions.contains_key(&target.native.native_id));
    drop(sessions);
    let (identity, source) = catalog(service, login, target.scope).await?;
    validate_claude_creation_model(&selection, identity, source)?;
    let model = ClaudeLaunchModel::from_selection(selection, target.scope);
    ensure!(allowed(service, login));
    let files = DeliveryDirectory::new(service)?;
    let mut runtime = service
        .claude
        .launch_verified_creation_with_files(&target.native, Some(model), Some(files.path()))
        .await?;
    let native = target.native.clone();
    let target_scope = target.scope;
    let permission = runtime.permission_mode().to_owned();
    let checked = spawn_blocking(move || native.control_scope(&permission, target_scope)).await;
    if let Ok(Ok(scope)) = checked
        && runtime.session_id() == target.native.native_id
        && allowed(service, login)
    {
        return Ok((runtime, scope, files));
    }
    let _ = runtime.close().await;
    anyhow::bail!("Claude creation owner changed")
}

async fn create_once(service: &Shared, login: &str, request: CreateRequest) -> Response {
    let id = request.id;
    let Ok(target) = resolve(service, login, request.project_key, id).await else {
        return unavailable();
    };
    let choice = request.selection;
    let intent = digest((
        "claude-create-v1",
        login,
        &request.first_message,
        &choice.model,
        &choice.effort,
        choice.manual_model,
        choice.manual_effort,
    ));
    let binding = digest((
        "claude-cli-v1",
        &target.native.origin,
        &target.native.profile_dir,
        target.scope,
    ));
    let session = format!("claude:local:{id}");
    let accepted = |replayed: bool| {
        Json(json!({"status":"accepted", "id":id, "replayed":replayed, "result":{"id":session}}))
            .into_response()
    };
    let unknown = |replayed: bool| {
        Json(json!({"status":"unknown", "id":id, "replayed":replayed, "message":"请检查 Claude 原会话列表，首条消息结果待核对"})).into_response()
    };
    let dispatch = service.claude_controls.dispatch.lock().await;
    if !allowed(service, login) {
        return denied();
    }
    let receipts = service.receipts.clone();
    let reservation = spawn_blocking(move || receipts.reserve_creation(id, intent, binding)).await;
    match reservation {
        Ok(Ok(CreationReservation::Reserved)) => {}
        Ok(Ok(CreationReservation::Unknown)) => return unknown(true),
        Ok(Ok(CreationReservation::Created {
            thread_id,
            complete,
        })) if thread_id == id => {
            if !complete {
                let receipts = service.receipts.clone();
                if !matches!(
                    spawn_blocking(move || receipts.mark_complete(id, intent, binding, id)).await,
                    Ok(Ok(()))
                ) {
                    return unknown(true);
                }
            }
            return accepted(true);
        }
        _ => {
            return error(
                StatusCode::CONFLICT,
                "无法核验 Claude 创建回执，请检查原请求和会话列表",
            );
        }
    }
    let (runtime, scope, files) = match start(service, login, &target, choice).await {
        Ok(owner) => owner,
        Err(reason) => {
            let receipts = service.receipts.clone();
            let released = spawn_blocking(move || {
                receipts.release_pending(id, intent, binding, &DispatchFailure::NotSent(reason))
            })
            .await;
            if !matches!(released, Ok(Ok(()))) {
                return unknown(false);
            }
            return Json(json!({"status":"blocked", "id":id, "message":"未能核验 Claude 项目、模型或运行环境，请刷新后重试"})).into_response();
        }
    };
    let runtime = Arc::new(runtime);
    let generation = runtime.owner_generation();
    let message = Uuid::new_v4();
    let sent = runtime
        .send_text_with_message_uuid(generation, id, Some(message), &request.first_message)
        .await;
    attach(
        service,
        Owner {
            login: login.to_owned(),
            scope,
            runtime,
            files,
            last_send: Some(id),
            settings: None,
        },
    )
    .await;
    drop(dispatch);
    if sent.is_err()
        || service
            .claude
            .wait_for_created_message(&target.native, message)
            .await
            .is_none()
    {
        return unknown(false);
    }
    let receipts = service.receipts.clone();
    let saved = spawn_blocking(move || {
        receipts.record_created(id, intent, binding, id)?;
        receipts.mark_complete(id, intent, binding, id)
    })
    .await;
    match saved {
        Ok(Ok(())) => accepted(false),
        _ => unknown(false),
    }
}
