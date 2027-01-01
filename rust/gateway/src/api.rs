use crate::creation::{CreateFailure, CreateIntent, CreationProject, create_chat};
use crate::projects::{
    inspect_selected_local_project, list_trusted_local_projects, project_response,
    registered_project_response, resolve_registered_local_project, resolve_trusted_local_project,
};
use crate::trust::{TrustFailure, TrustProject, trust_local_project};
use crate::workspace::local_workspace_root;
use crate::{
    assets,
    auth::{Auth, LoginFailure, LoginProof, RequestClient},
    server::Gateway,
    timeline,
};
use axum::{
    Json, Router,
    body::{Body, Bytes},
    extract::{ConnectInfo, DefaultBodyLimit, Extension, Path, Query, RawQuery, Request, State},
    http::{HeaderMap, Method, StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use bridge_app::{LiveSession, submit};
use bridge_codex::accounts::readonly_accounts_snapshot;
use bridge_codex::live::JoinedQuestion;
use bridge_codex::{ApprovalResponse as CodexApprovalResponse, ApprovalResponseError};
use bridge_codex::{LocalRuntime, PendingCodexThread, ResumeFailure};
use bridge_codex::{
    ModelSettingsFailure, prepare_async_question_answer, visible_async_question_request,
};
use bridge_domain::{
    Delivery, DiscoveryDiagnostics, DiscoveryPhase, DiscoveryReason, Operation, Source,
};
use bridge_domain::{Search, valid_codex_turn_id};
use bridge_storage::TransferUsageRecord;
use futures_util::stream;
use http_body_util::{BodyExt, StreamBody};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    net::IpAddr,
    path::PathBuf,
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use subtle::ConstantTimeEq;
use uuid::Uuid;

pub(crate) type Shared = Arc<Gateway>;

pub(crate) mod activity;
pub(crate) mod antigravity;
pub(crate) mod claude_control;
mod claude_ssh;
mod cli_connections;
mod client_accounts;
mod codex_fork;
pub(crate) mod codex_images;
mod codex_modes;
pub(crate) mod codex_prediction;
pub(crate) mod deepseek;
mod desktop_uploads;
pub(crate) mod history_sync;
pub(crate) mod local_history;
mod organization;
pub(crate) mod pins;
mod prediction;
#[cfg(target_os = "linux")]
mod terminal;
pub(crate) mod zcode;

#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
struct ProjectQuery {
    kind: Option<String>,
    entry: Option<String>,
    host: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
struct DiagnosticsQuery {
    thread: Option<Uuid>,
}

#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
struct DesktopListQuery {
    entry: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
struct TerminalQuery {
    host: Option<String>,
    scope: Option<String>,
    directory: Option<String>,
    id: Option<Uuid>,
    after: Option<u64>,
    wait_ms: Option<u64>,
    mode: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct TerminalInput {
    action: String,
    id: Uuid,
    command: Option<String>,
    directory: Option<String>,
    after: Option<u64>,
    wait_ms: Option<u64>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum TerminalRequest {
    #[cfg(target_os = "linux")]
    Interactive(terminal::Action),
    Command(TerminalInput),
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct DesktopDetailQuery {
    entry: Option<String>,
    session_id: String,
    history_before: Option<String>,
    history_limit: Option<usize>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct DiagnosticsHost {
    host: String,
    #[serde(flatten)]
    diagnostics: DiscoveryDiagnostics,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct DiagnosticsEnvelope {
    schema_version: u16,
    generated_at: u64,
    remote_host_count: usize,
    hosts: Vec<DiagnosticsHost>,
}

fn codex_enabled(service: &Gateway) -> bool {
    service
        .codex_enabled
        .load(std::sync::atomic::Ordering::Acquire)
}

async fn projects(State(service): State<Shared>, Query(query): Query<ProjectQuery>) -> Response {
    if !codex_enabled(&service) {
        return error(StatusCode::SERVICE_UNAVAILABLE, "本机 Codex 入口未启用");
    }
    if !service.local_management {
        return Json(json!({
            "projects": [],
            "environments": [{"key":"desktop|local","host":"local","type":"desktop","name":"此电脑"}],
            "createModels": false,
            "canBrowse": false
        }))
        .into_response();
    }
    if query
        .entry
        .as_deref()
        .is_some_and(|entry| entry != "desktop")
    {
        return error(
            StatusCode::NOT_IMPLEMENTED,
            "Rust Gateway 当前仅提供本机 Codex App 的独立会话创建能力",
        );
    }
    if query.host.as_deref().is_some_and(|host| host != "local") {
        return error(
            StatusCode::NOT_IMPLEMENTED,
            "Rust Gateway 当前不支持远程 CLI 项目发现",
        );
    }
    let create_models = service
        .creation_factory
        .supports_models(&service.profile.codex_home);
    if query.kind.as_deref() == Some("cli") {
        let entries = match crate::projects::cli_projects(
            &service.codex,
            &service.cli_project_registry,
        )
        .await
        {
            Ok(entries) => entries,
            Err(_) => return error(StatusCode::SERVICE_UNAVAILABLE, "本机 CLI 项目登记暂不可用"),
        };
        let rows = entries
            .iter()
            .map(crate::projects::cli_project_response)
            .collect::<Vec<_>>();
        return Json(json!({
            "projects":rows, "environments":[{"key":"cli|local","host":"local","type":"cli","name":"此电脑 · Codex CLI"}],
            "createModels":create_models, "createModelsRequireNativeProject":true, "canBrowse":true
        })).into_response();
    }
    if query.kind.as_deref().is_some_and(|kind| kind != "desktop") {
        return error(StatusCode::BAD_REQUEST, "项目来源无效");
    }
    let registered = match service.project_registry.list() {
        Ok(projects) => projects,
        Err(_) => {
            return Json(json!({
                "projects": [],
                "environments": [{"key":"desktop|local","host":"local","type":"desktop","name":"此电脑"}],
                "createModels": create_models,
                "createModelsRequireNativeProject": true,
                "canBrowse": true,
                "projectWarning": "本机项目登记暂不可用；仍可创建独立聊天"
            }))
            .into_response();
        }
    };
    match list_trusted_local_projects(
        service.creation_factory.as_ref(),
        &service.creation_slots,
        service.profile.codex_home.clone(),
    )
    .await
    {
        Ok(native) => {
            let mut rows = Vec::new();
            let mut registered_native = std::collections::HashSet::new();
            for entry in &registered {
                let Ok(identity) = inspect_selected_local_project(&entry.cwd) else {
                    continue;
                };
                if identity.object_id != entry.object_id {
                    continue;
                }
                let matching_ids = native
                    .iter()
                    .filter(|project| {
                        project.identity.canonical_path == entry.cwd
                            && project.identity.object_id == entry.object_id
                    })
                    .map(|project| project.id.as_str())
                    .collect::<std::collections::HashSet<_>>();
                let native_project = matching_ids.len() == 1;
                if native_project {
                    registered_native.insert((entry.cwd.clone(), entry.object_id.clone()));
                }
                rows.push(registered_project_response(entry, native_project));
            }
            rows.extend(
                native
                    .iter()
                    .filter(|project| {
                        !registered_native.contains(&(
                            project.identity.canonical_path.clone(),
                            project.identity.object_id.clone(),
                        ))
                    })
                    .map(project_response),
            );
            rows.sort_by(|first, second| {
                first["name"]
                    .as_str()
                    .unwrap_or_default()
                    .to_lowercase()
                    .cmp(&second["name"].as_str().unwrap_or_default().to_lowercase())
                    .then_with(|| first["cwd"].as_str().cmp(&second["cwd"].as_str()))
                    .then_with(|| first["key"].as_str().cmp(&second["key"].as_str()))
            });
            Json(json!({
                "projects": rows,
                "environments": [{"key":"desktop|local","host":"local","type":"desktop","name":"此电脑"}],
                "createModels": create_models,
                "createModelsRequireNativeProject": true,
                "canBrowse": true
            }))
            .into_response()
        }
        Err(_) => {
            let rows = registered
                .iter()
                .filter_map(|entry| {
                    let identity = inspect_selected_local_project(&entry.cwd).ok()?;
                    (identity.object_id == entry.object_id)
                        .then(|| registered_project_response(entry, false))
                })
                .collect::<Vec<_>>();
            Json(json!({
                "projects": rows,
                "environments": [{"key":"desktop|local","host":"local","type":"desktop","name":"此电脑"}],
                "createModels": create_models,
                "createModelsRequireNativeProject": true,
                "canBrowse": true,
                "projectWarning": "Codex App 项目列表暂不可用；仍可浏览目录或创建独立聊天"
            }))
            .into_response()
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ProjectRegisterRequest {
    path: String,
    #[serde(default)]
    create_directory: bool,
    host: String,
    #[serde(default)]
    kind: Option<String>,
}

async fn register_project(
    State(service): State<Shared>,
    Json(input): Json<ProjectRegisterRequest>,
) -> Response {
    if !service.local_management {
        return error(StatusCode::FORBIDDEN, "本机项目仅可由桌面控制台管理");
    }
    if !codex_enabled(&service) {
        return error(StatusCode::SERVICE_UNAVAILABLE, "本机 Codex 入口未启用");
    }
    let cli = input.kind.as_deref() == Some("cli");
    if input.host != "local" || !matches!(input.kind.as_deref(), None | Some("desktop" | "cli")) {
        return error(
            StatusCode::NOT_IMPLEMENTED,
            "Rust Gateway 当前仅支持登记本机 Codex 项目",
        );
    }
    if input.create_directory {
        return error(
            StatusCode::BAD_REQUEST,
            "请先在目录选择器中创建文件夹，再选择该目录",
        );
    }
    let identity = match inspect_selected_local_project(&input.path) {
        Ok(identity) => identity,
        Err(message) => return error(StatusCode::BAD_REQUEST, &message),
    };
    let registry = if cli {
        &service.cli_project_registry
    } else {
        &service.project_registry
    };
    let entry = match registry.save(&identity.canonical_path, &identity.object_id) {
        Ok(entry) => entry,
        Err(_) => return error(StatusCode::SERVICE_UNAVAILABLE, "无法安全保存项目登记"),
    };
    let current = match inspect_selected_local_project(&identity.canonical_path) {
        Ok(current) => current,
        Err(message) => return error(StatusCode::CONFLICT, &message),
    };
    if current.object_id != identity.object_id {
        return error(StatusCode::CONFLICT, "项目目录已变化，请重新选择目录");
    }
    let project = if cli {
        crate::projects::cli_project_response(&entry)
    } else {
        registered_project_response(&entry, false)
    };
    Json(json!({"project":project})).into_response()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ProjectBrowseRequest {
    host: String,
    #[serde(default)]
    path: Option<String>,
    #[serde(default)]
    hidden: bool,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    identity: Option<Value>,
}

async fn project_browse(
    State(service): State<Shared>,
    Json(input): Json<ProjectBrowseRequest>,
) -> Response {
    if !service.local_management {
        return error(StatusCode::FORBIDDEN, "本机目录仅可由桌面控制台浏览");
    }
    if input.host != "local" {
        return error(
            StatusCode::NOT_IMPLEMENTED,
            "Rust Gateway 当前仅支持浏览本机目录",
        );
    }
    match crate::projects::browse_local_project_directories(
        input.path.as_deref(),
        input.hidden,
        input.name.as_deref(),
        input.identity.as_ref(),
    ) {
        Ok(value) => Json(value).into_response(),
        Err(message) => error(StatusCode::BAD_REQUEST, &message),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProjectTrustRequest {
    key: String,
    confirmed: bool,
    #[serde(default)]
    confirmation: Option<String>,
}

async fn project_trust(
    State(service): State<Shared>,
    Json(input): Json<ProjectTrustRequest>,
) -> Response {
    if !service.local_management {
        return error(StatusCode::FORBIDDEN, "本机项目仅可由桌面控制台管理");
    }
    match service.project_registry.get(&input.key) {
        Ok(Some(entry)) => match trust_local_project(
            service.creation_factory.as_ref(),
            &service.creation_slots,
            service.profile.codex_home.clone(),
            TrustProject {
                key: &entry.key,
                cwd: &entry.cwd,
                expected_identity: &entry.object_id,
                confirmed: input.confirmed,
                confirmation: input.confirmation.as_deref(),
            },
        )
        .await
        {
            Ok(value) => Json(value).into_response(),
            Err(TrustFailure::NotSent(message)) => error(StatusCode::SERVICE_UNAVAILABLE, &message),
            Err(TrustFailure::Unknown(message) | TrustFailure::Conflict(message)) => {
                error(StatusCode::CONFLICT, &message)
            }
            Err(TrustFailure::Unavailable(message)) => {
                error(StatusCode::SERVICE_UNAVAILABLE, &message)
            }
        },
        Ok(None) => match resolve_trusted_local_project(
            service.creation_factory.as_ref(),
            &service.creation_slots,
            service.profile.codex_home.clone(),
            &input.key,
        )
        .await
        {
            Ok(Some(_)) => Json(json!({"required":false})).into_response(),
            Ok(None) => error(
                StatusCode::CONFLICT,
                "请重新选择由 Codex App 登记的本机项目",
            ),
            Err(message) => error(StatusCode::SERVICE_UNAVAILABLE, &message),
        },
        Err(_) => error(StatusCode::BAD_REQUEST, "项目标识无效"),
    }
}

#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
struct CreateQuery {
    entry: Option<String>,
    host: Option<String>,
}

#[derive(Deserialize)]
struct CreateRequest {
    #[serde(flatten)]
    choice: bridge_codex::catalog::creation::Choice,
    id: Uuid,
    project: String,
    title: String,
    #[serde(default, deserialize_with = "desktop_kind")]
    kind: Option<String>,
}

fn desktop_kind<'de, D>(deserializer: D) -> Result<Option<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    String::deserialize(deserializer).map(Some)
}

async fn resolve_creation_project(
    service: &Gateway,
    key: &str,
    cli: bool,
) -> Result<CreationProject, Response> {
    if !codex_enabled(service) {
        return Err(error(
            StatusCode::SERVICE_UNAVAILABLE,
            "本机 Codex 入口未启用",
        ));
    }
    if !cli && key == "local|independent" {
        return Ok(CreationProject::Independent);
    }
    if !service.local_management {
        return Err(error(StatusCode::FORBIDDEN, "本机项目仅可由桌面控制台管理"));
    }
    if cli {
        let Some(key) = key.strip_prefix("cli|local|directory:") else {
            return Err(error(StatusCode::BAD_REQUEST, "CLI 项目标识无效"));
        };
        let key = format!("local|directory:{key}");
        let entries = crate::projects::cli_projects(&service.codex, &service.cli_project_registry)
            .await
            .map_err(|_| error(StatusCode::SERVICE_UNAVAILABLE, "本机 CLI 目录登记暂不可用"))?;
        return entries
            .into_iter()
            .find(|entry| entry.key == key)
            .map(CreationProject::Cli)
            .ok_or_else(|| error(StatusCode::CONFLICT, "CLI 项目目录已变化，请重新选择"));
    }
    if key.starts_with("cli|") {
        return Err(error(StatusCode::BAD_REQUEST, "项目类型与聊天类型不一致"));
    }
    let registered = service
        .project_registry
        .get(key)
        .map_err(|_| error(StatusCode::BAD_REQUEST, "项目标识无效"))?;
    let factory = service.creation_factory.as_ref();
    let slots = &service.creation_slots;
    let home = service.profile.codex_home.clone();
    let result = match registered {
        Some(entry) => resolve_registered_local_project(factory, slots, home, &entry).await,
        None => resolve_trusted_local_project(factory, slots, home, key).await,
    };
    match result {
        Ok(Some(project)) => Ok(CreationProject::App(project)),
        Ok(None) => Err(error(
            StatusCode::CONFLICT,
            "所选目录尚未由 Codex App 登记为原生项目，或项目目录已变化，请在电脑 App 添加该目录后刷新",
        )),
        Err(message) => Err(error(StatusCode::SERVICE_UNAVAILABLE, &message)),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProjectModelsQuery {
    entry: Option<String>,
    host: Option<String>,
    kind: String,
    project: String,
    #[serde(rename = "refresh")]
    _refresh: Option<bool>,
}

async fn project_models(
    State(service): State<Shared>,
    Query(query): Query<ProjectModelsQuery>,
) -> Response {
    if !service.local_management {
        return error(StatusCode::FORBIDDEN, "仅本机管理入口可读取新建聊天模型");
    }
    let cli = query.kind == "cli";
    if !matches!(query.kind.as_str(), "desktop" | "cli")
        || query.entry.as_deref().is_some_and(|v| v != "desktop")
        || query.host.as_deref().is_some_and(|v| v != "local")
    {
        return error(
            StatusCode::NOT_IMPLEMENTED,
            "当前仅支持本机 Codex 新建聊天模型",
        );
    }
    let project = match resolve_creation_project(&service, &query.project, cli).await {
        Ok(project) => project,
        Err(response) => return response,
    };
    let Ok(_slot) = service.creation_slots.clone().try_acquire_owned() else {
        return error(
            StatusCode::SERVICE_UNAVAILABLE,
            "Codex 正在处理其他操作，请稍后再试",
        );
    };
    let factory = service.creation_factory.as_ref();
    let Ok(runtime) = factory.select(service.profile.codex_home.clone()).await else {
        return error(StatusCode::SERVICE_UNAVAILABLE, "本机 Codex 运行时不可用");
    };
    let Ok(mut app) = factory.connect_owner(&runtime, cli).await else {
        return error(
            StatusCode::SERVICE_UNAVAILABLE,
            "新建模型目录需要已运行的 Codex 原生服务",
        );
    };
    let catalog = app.catalog(&project.scope(), project.directory()).await;
    match (catalog, app.close().await) {
        (Ok(current), Ok(())) => Json(current.project()).into_response(),
        _ => error(
            StatusCode::SERVICE_UNAVAILABLE,
            "无法核验新建聊天的模型目录，请刷新重试",
        ),
    }
}

async fn create_session(
    State(service): State<Shared>,
    Query(query): Query<CreateQuery>,
    Json(input): Json<CreateRequest>,
) -> Response {
    if query
        .entry
        .as_deref()
        .is_some_and(|entry| entry != "desktop")
        || query.host.as_deref().is_some_and(|host| host != "local")
    {
        return error(
            StatusCode::NOT_IMPLEMENTED,
            "Rust Gateway 仅支持本机 Codex App 与 CLI 会话创建",
        );
    }
    let cli = input.kind.as_deref() == Some("cli");
    if !matches!(input.kind.as_deref(), None | Some("desktop" | "cli")) {
        return error(
            StatusCode::NOT_IMPLEMENTED,
            "Rust Gateway 仅支持本机 Codex App 与 CLI 会话创建",
        );
    }
    if input.id.is_nil() {
        return error(StatusCode::BAD_REQUEST, "创建请求标识无效");
    }
    if input.title.chars().count() > 120 || input.title.chars().any(char::is_control) {
        return error(StatusCode::BAD_REQUEST, "聊天标题无效");
    }
    if input.choice.selection().is_some() && !service.local_management {
        return error(StatusCode::FORBIDDEN, "仅本机管理入口可指定新建聊天模型");
    }
    let project = match resolve_creation_project(&service, &input.project, cli).await {
        Ok(project) => project,
        Err(response) => return response,
    };
    let created = create_chat(
        &service.receipts,
        &service.profile_root,
        service.creation_factory.as_ref(),
        &service.creation_slots,
        service.profile.codex_home.clone(),
        CreateIntent {
            id: input.id,
            title: input.title.trim(),
            choice: &input.choice,
        },
        project,
    )
    .await;
    match created {
        Err(CreateFailure::InvalidModel) => error(
            StatusCode::CONFLICT,
            "所选模型、思考强度或当前接入已变化，请刷新模型目录后重新选择",
        ),
        Ok(id) if cli => {
            Json(json!({"id":id,"host":"local","opened":false,"message":"已创建 Codex CLI 聊天"}))
                .into_response()
        }
        Ok(id) => {
            let opened = service.creation_factory.open_thread(id);
            Json(json!({"id":id,"host":"local","opened":opened,
                "message":if opened {"已创建，正在连接桌面 App"} else {"聊天已创建，请在电脑 App 打开后重新连接"}})).into_response()
        }
        Err(CreateFailure::NotSent(message)) => {
            let _ = message;
            error(
                StatusCode::SERVICE_UNAVAILABLE,
                "Codex 尚未接收新建请求；未创建聊天，可以检查运行时后重试",
            )
        }
        Err(CreateFailure::Unknown(message)) => {
            let _ = message;
            error(
                StatusCode::CONFLICT,
                "创建或核验结果尚未确认；请刷新会话列表检查，不会自动重放写入",
            )
        }
        Err(CreateFailure::Conflict(message)) => {
            let _ = message;
            error(
                StatusCode::CONFLICT,
                "创建请求标识已用于其他内容或运行时；请检查会话列表后使用新的请求标识",
            )
        }
        Err(CreateFailure::Unavailable(message)) => {
            let _ = message;
            error(
                StatusCode::SERVICE_UNAVAILABLE,
                "无法安全使用本机 Codex App 运行时或独立工作目录",
            )
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ClaudeListQuery {
    entry: Option<String>,
    host: Option<String>,
}

fn claude_response(
    service: &Gateway,
    headers: &HeaderMap,
    owner: &str,
    result: Result<Value, Response>,
) -> Response {
    if service.auth.session_owner(headers).as_deref() != Some(owner) {
        return error(StatusCode::UNAUTHORIZED, "请登录");
    }
    match result {
        Ok(value) => Json(value).into_response(),
        Err(response) => response,
    }
}

async fn claude_list(
    State(service): State<Shared>,
    Query(query): Query<ClaudeListQuery>,
    Extension(TransferOwner(owner)): Extension<TransferOwner>,
    headers: HeaderMap,
) -> Response {
    if query
        .entry
        .as_deref()
        .is_some_and(|entry| !entry.is_empty())
    {
        return error(
            StatusCode::NOT_IMPLEMENTED,
            "Rust Claude CLI 预览暂不支持选择其他 profile",
        );
    }
    if let Some(host) = query.host.as_deref() {
        let result = claude_ssh::list(&service, host).await;
        return claude_response(&service, &headers, &owner, result);
    }
    let store = service.claude.clone();
    let checkpoint = service.mobile_events.checkpoint();
    match tokio::time::timeout(
        Duration::from_secs(5),
        tokio::task::spawn_blocking(move || store.list()),
    )
    .await
    {
        Ok(Ok(Ok(listing))) => {
            let mut value = json!(listing);
            if let Err(response) = pins::decorate(
                &service,
                pins::claude_scope(&service),
                value["sessions"].as_array_mut().unwrap(),
            )
            .await
            {
                return response;
            }
            let hosts = claude_ssh::hosts(&service).await;
            if !hosts.is_empty() {
                value["remoteHosts"] = json!(hosts);
            }
            if let Ok(checkpoint) = checkpoint {
                value["notificationRead"] = checkpoint;
            }
            claude_response(&service, &headers, &owner, Ok(value))
        }
        Ok(Ok(Err(cause))) => {
            eprintln!("读取 Claude CLI 会话列表失败：{cause:#}");
            error(
                StatusCode::SERVICE_UNAVAILABLE,
                "无法读取 Claude CLI 会话历史",
            )
        }
        Ok(Err(cause)) => {
            eprintln!("读取 Claude CLI 会话列表任务失败：{cause:#}");
            error(
                StatusCode::SERVICE_UNAVAILABLE,
                "无法读取 Claude CLI 会话历史",
            )
        }
        Err(_) => error(
            StatusCode::SERVICE_UNAVAILABLE,
            "读取 Claude CLI 会话历史超时",
        ),
    }
}

async fn claude_detail(
    State(service): State<Shared>,
    Query(query): Query<DesktopDetailQuery>,
    Extension(TransferOwner(owner)): Extension<TransferOwner>,
    headers: HeaderMap,
) -> Response {
    if query
        .entry
        .as_deref()
        .is_some_and(|entry| !entry.is_empty())
    {
        return error(
            StatusCode::NOT_IMPLEMENTED,
            "Rust Claude CLI 预览暂不支持选择其他 profile",
        );
    }
    let limit = query.history_limit.unwrap_or(40);
    if query.session_id.starts_with("claude:remote-") {
        let result =
            claude_ssh::detail(&service, query.session_id, query.history_before, limit).await;
        return claude_response(&service, &headers, &owner, result);
    }
    let store = service.claude.clone();
    let session_id = query.session_id;
    let checkpoint = service
        .mobile_events
        .desktop_checkpoint(crate::notifications::CLAUDE_HOST, &session_id);
    let history_before = query.history_before;
    match tokio::time::timeout(
        Duration::from_secs(5),
        tokio::task::spawn_blocking(move || {
            store.saved_history(&session_id, history_before.as_deref(), limit)
        }),
    )
    .await
    {
        Ok(Ok(Ok(detail))) => {
            let mut value = json!(detail);
            claude_control::decorate(
                &service,
                &owner,
                &detail.session.id,
                &detail.session_guard,
                &mut value["session"],
            )
            .await;
            if let Err(response) = pins::decorate(
                &service,
                pins::claude_scope(&service),
                std::slice::from_mut(&mut value["session"]),
            )
            .await
            {
                return response;
            }
            if value["session"]["controlRevision"].is_string() {
                value["capabilities"] = value["session"]["capabilities"].clone();
                value["readOnly"] = value["session"]["readOnly"].clone();
                value["draftAccountIdentity"] = value["session"]["draftAccountIdentity"].clone();
            }
            if let Some(checkpoint) = checkpoint {
                value["notificationRead"] = checkpoint;
            }
            claude_response(&service, &headers, &owner, Ok(value))
        }
        Ok(Ok(Err(cause))) => {
            let message = cause.to_string();
            let status = if message.contains("找不到 Claude") {
                StatusCode::NOT_FOUND
            } else if message.contains("分页大小无效")
                || message.contains("游标无效")
                || message.contains("历史已变化")
            {
                StatusCode::BAD_REQUEST
            } else {
                StatusCode::SERVICE_UNAVAILABLE
            };
            error(status, "无法读取 Claude CLI 会话历史")
        }
        Ok(Err(cause)) => {
            eprintln!("读取 Claude CLI 会话详情任务失败：{cause:#}");
            error(
                StatusCode::SERVICE_UNAVAILABLE,
                "无法读取 Claude CLI 会话历史",
            )
        }
        Err(_) => error(
            StatusCode::SERVICE_UNAVAILABLE,
            "读取 Claude CLI 会话历史超时",
        ),
    }
}

fn terminal_directory(
    project_root: &std::path::Path,
    directory: &str,
) -> Result<PathBuf, (StatusCode, &'static str)> {
    if directory == "project" {
        if project_root.is_absolute() && project_root.is_dir() {
            return Ok(project_root.to_path_buf());
        }
        return Err((StatusCode::BAD_REQUEST, "聊天项目目录不可用"));
    }
    if directory != "home" {
        return Err((StatusCode::BAD_REQUEST, "无效终端目录范围"));
    }
    let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) else {
        return Err((StatusCode::BAD_REQUEST, "无法核验当前用户的主目录"));
    };
    let home = PathBuf::from(home);
    if !home.is_absolute()
        || home
            .as_os_str()
            .to_string_lossy()
            .bytes()
            .any(|byte| byte == 0)
    {
        return Err((StatusCode::BAD_REQUEST, "当前用户的主目录不可用"));
    }
    if !home.is_dir() {
        return Err((StatusCode::BAD_REQUEST, "当前用户的主目录不可用"));
    }
    if std::fs::read_dir(&home).is_err() {
        return Err((StatusCode::FORBIDDEN, "没有权限进入终端目录"));
    }
    std::fs::canonicalize(home).map_err(|_| (StatusCode::BAD_REQUEST, "当前用户的主目录不可用"))
}

async fn terminal_read(
    State(service): State<Shared>,
    Path(id): Path<Uuid>,
    Query(query): Query<TerminalQuery>,
    request: Request,
) -> Response {
    if !matches!(query.scope.as_deref(), None | Some("project"))
        || query
            .mode
            .as_deref()
            .is_some_and(|mode| !matches!(mode, "pty" | "command"))
    {
        return error(StatusCode::BAD_REQUEST, "终端主机或模式无效");
    }
    let directory = query.directory.as_deref().unwrap_or("project");
    if !matches!(directory, "project" | "home") {
        return error(StatusCode::BAD_REQUEST, "无效终端目录范围");
    }
    if !matches!(query.host.as_deref(), None | Some("local")) {
        #[cfg(target_os = "linux")]
        if query.mode.as_deref() == Some("pty") {
            return terminal::remote::read(service, id, query, request).await;
        }
        #[cfg(target_os = "linux")]
        return terminal::remote::command::read(service, id, query, request).await;
        #[cfg(not(target_os = "linux"))]
        return error(StatusCode::BAD_REQUEST, "终端主机或模式无效");
    }
    #[cfg(target_os = "linux")]
    if query.mode.as_deref() == Some("pty") {
        return terminal::read(service, id, query, request).await;
    }
    if !crate::workspace::local_access(&service) {
        return error(StatusCode::FORBIDDEN, "本机工作区仅可通过本机入口读取");
    }
    if crate::updates::wants_websocket(request.headers()) {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let Some(owner) = service.auth.session_owner(request.headers()) else {
        return error(StatusCode::UNAUTHORIZED, "请登录");
    };
    let Some(terminal_id) = query.id else {
        let project_root =
            match local_workspace_root(&service, id, query.host.as_deref(), query.scope.as_deref())
                .await
            {
                Ok(root) => root,
                Err(response) => return response,
            };
        let root = match terminal_directory(&project_root, directory) {
            Ok(root) => root,
            Err((status, message)) => return error(status, message),
        };
        let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".into());
        return Json(
            json!({"cwd":root,"host":"local","mode":"command","directory":directory,"shell":shell}),
        )
        .into_response();
    };
    let after = query.after.unwrap_or(0);
    if after > 1_000_000_000_000 {
        return error(StatusCode::BAD_REQUEST, "无效输出游标");
    }
    match service
        .terminals
        .read(&owner, id, terminal_id, after, query.wait_ms.unwrap_or(0))
        .await
    {
        Ok(_)
            if !service.auth.active_owner(&owner) || !crate::workspace::local_access(&service) =>
        {
            StatusCode::FORBIDDEN.into_response()
        }
        Ok(mut value) => {
            value["host"] = json!("local");
            value["mode"] = json!("command");
            Json(value).into_response()
        }
        Err(error_value) => error(StatusCode::NOT_FOUND, &error_value.to_string()),
    }
}

async fn terminal_write(
    State(service): State<Shared>,
    Path(id): Path<Uuid>,
    Query(query): Query<TerminalQuery>,
    Extension(client): Extension<RequestClient>,
    headers: HeaderMap,
    Json(input): Json<TerminalRequest>,
) -> Response {
    if query.id.is_some()
        || query.after.is_some()
        || query.wait_ms.is_some()
        || !matches!(query.scope.as_deref(), None | Some("project"))
        || !matches!(query.directory.as_deref(), None | Some("home" | "project"))
    {
        return error(StatusCode::BAD_REQUEST, "终端参数无效");
    }
    let Some(owner) = service.auth.session_owner(&headers) else {
        return error(StatusCode::UNAUTHORIZED, "请登录");
    };
    let input = match (query.mode.as_deref(), input) {
        #[cfg(target_os = "linux")]
        (Some("pty"), TerminalRequest::Interactive(action)) if query.directory.is_none() => {
            if let Some(host) = query.host.as_ref().filter(|host| host.as_str() != "local") {
                return terminal::remote::write(service, client, owner, id, host.clone(), action)
                    .await;
            }
            return terminal::write(service, client, owner, id, action).await;
        }
        (None | Some("command"), TerminalRequest::Command(command)) => {
            if !matches!(query.host.as_deref(), None | Some("local")) {
                #[cfg(target_os = "linux")]
                return {
                    let host = query.host.clone().unwrap();
                    terminal::remote::command::write(
                        service, client, owner, id, host, query, command,
                    )
                    .await
                };
                #[cfg(not(target_os = "linux"))]
                return error(StatusCode::BAD_REQUEST, "终端主机或模式无效");
            }
            command
        }
        _ => return error(StatusCode::BAD_REQUEST, "终端模式无效"),
    };
    if !crate::workspace::local_access(&service) {
        return error(StatusCode::FORBIDDEN, "本机工作区仅可通过本机入口读取");
    }
    if !matches!(input.action.as_str(), "start" | "read" | "stop") {
        return error(StatusCode::BAD_REQUEST, "命令终端操作无效");
    }
    let directory = input
        .directory
        .as_deref()
        .or(query.directory.as_deref())
        .unwrap_or("project");
    if !matches!(directory, "project" | "home") {
        return error(StatusCode::BAD_REQUEST, "无效终端目录范围");
    }
    let result = match input.action.as_str() {
        "start" => {
            let project_root = match local_workspace_root(
                &service,
                id,
                query.host.as_deref(),
                query.scope.as_deref(),
            )
            .await
            {
                Ok(root) => root,
                Err(response) => return response,
            };
            let root = match terminal_directory(&project_root, directory) {
                Ok(root) => root,
                Err((status, message)) => return error(status, message),
            };
            let Some(command) = input.command.as_deref() else {
                return error(StatusCode::BAD_REQUEST, "请输入有效命令");
            };
            let gateway = Arc::downgrade(&service);
            service
                .terminals
                .start(&owner, id, input.id, &root, command, move |owner| {
                    gateway
                        .upgrade()
                        .is_some_and(|service| crate::terminals::permitted(&service, client, owner))
                })
                .await
        }
        "read" => {
            service
                .terminals
                .read(
                    &owner,
                    id,
                    input.id,
                    input.after.unwrap_or(0),
                    input.wait_ms.unwrap_or(0),
                )
                .await
        }
        "stop" => {
            service
                .terminals
                .stop(&owner, id, input.id, input.after.unwrap_or(0))
                .await
        }
        _ => unreachable!(),
    };
    if !crate::terminals::permitted(&service, client, &owner) {
        return StatusCode::FORBIDDEN.into_response();
    }
    match result {
        Ok(mut value) => {
            value["host"] = json!("local");
            value["mode"] = json!("command");
            Json(value).into_response()
        }
        Err(error_value) => error(StatusCode::BAD_REQUEST, &error_value.to_string()),
    }
}

pub fn router(state: Shared) -> Router {
    let routes = Router::new();
    #[cfg(target_os = "linux")]
    let routes = crate::harness::routes(routes);
    routes
        .route("/api/health", get(health))
        .route("/api/auth", get(auth))
        .route("/api/connection/prove", get(crate::lan::prove))
        .route("/api/connection/routes", post(crate::lan::renew))
        .route(
            "/api/display-preferences",
            get(crate::preferences::read).post(crate::preferences::write),
        )
        .route("/api/session-transfers", get(session_transfers))
        .route("/api/login", post(login))
        .route("/api/pair", post(pair))
        .route("/api/logout", post(logout))
        .route("/api/account", get(crate::accounts::quota))
        .route("/api/accounts", get(crate::accounts::list))
        .route(
            "/api/accounts/reset-dynamic",
            post(crate::accounts::outlook::toggle),
        )
        .route(
            "/api/accounts/reminders",
            post(crate::accounts::outlook::reminders),
        )
        .route(
            "/api/accounts/gemini-reset",
            get(crate::accounts::outlook::gemini).post(crate::accounts::outlook::configure_gemini),
        )
        .route(
            "/api/cli-connections",
            get(cli_connections::list).post(cli_connections::release),
        )
        .route("/api/accounts/details", post(crate::accounts::details))
        .route("/api/clients", get(clients).post(client_action))
        .route("/api/activity", post(activity::read))
        .route(
            "/api/updates",
            get(crate::updates::get_updates)
                .post(crate::updates::stream)
                .layer(DefaultBodyLimit::max(60000)),
        )
        .route("/api/mobile/update", get(crate::mobile_updates::check))
        .route(
            "/api/mobile/update/prepare",
            post(crate::mobile_updates::prepare),
        )
        .route(
            "/api/mobile/update/status/{id}",
            get(crate::mobile_updates::status),
        )
        .route(
            "/api/mobile/update/packages/{id}",
            get(crate::mobile_updates::download),
        )
        .route("/api/mobile/events", get(crate::mobile_events::events))
        .route("/api/mobile/events/read", post(crate::mobile_events::read))
        .route(
            "/api/notifications/defaults",
            get(crate::notifications::defaults).post(crate::notifications::defaults),
        )
        .route(
            "/api/notifications/channels/common",
            get(crate::notifications::common).post(crate::notifications::common),
        )
        .route(
            "/api/notifications/channels/webhook/endpoints",
            post(crate::notifications::webhook_endpoint),
        )
        .route(
            "/api/notifications/channels/webhook/url",
            post(crate::notifications::webhook_url),
        )
        .route(
            "/api/notifications/channels/{channel}/test",
            post(crate::notifications::channel_test),
        )
        .route(
            "/api/notifications/channels/{channel}",
            get(crate::notifications::channel).post(crate::notifications::channel),
        )
        .route("/api/projects", get(projects).post(register_project))
        .route("/api/projects/models", get(project_models))
        .route("/api/projects/browse", post(project_browse))
        .route("/api/projects/trust", post(project_trust))
        .route("/api/sessions", get(list).post(create_session))
        .route("/api/sessions/diagnostics", get(sessions_diagnostics))
        .route("/api/sessions/{id}", get(history))
        .route("/api/sessions/{id}/sync", get(history_sync::codex))
        .route("/api/sessions/{id}/subagents", get(subagents))
        .route(
            "/api/sessions/{id}/terminal",
            get(terminal_read).post(terminal_write),
        )
        .route("/api/sessions/{id}/reconnect", post(reconnect))
        .route(
            "/api/sessions/{id}/message-action",
            post(codex_fork::create).layer(DefaultBodyLimit::max(codex_fork::MAX_REQUEST_BYTES)),
        )
        .route(
            "/api/sessions/{id}/prediction",
            post(codex_prediction::generate),
        )
        .route("/api/sessions/{id}/settings", post(update_model_settings))
        .route("/api/sessions/{id}/send", post(send))
        .route("/api/sessions/{id}/continue-task", post(continue_task))
        .route(
            "/api/sessions/{id}/goal/{action}",
            post(codex_modes::control),
        )
        .route("/api/sessions/{id}/rename", post(rename))
        .route("/api/sessions/{id}/pin", post(pins::codex))
        .route("/api/desktop-sessions/{provider}/pin", post(pins::desktop))
        .route(
            "/api/desktop-sessions/{provider}/organization",
            get(organization::read).post(organization::write),
        )
        .route("/api/sessions/{id}/compact", post(compact))
        .route("/api/sessions/{id}/archive", post(archive))
        .route(
            "/api/sessions/{id}/organization",
            get(organization_read).post(organization_write),
        )
        .route(
            "/api/sessions/{id}/delete",
            get(delete_preview).post(delete_write),
        )
        .route("/api/sessions/{id}/stop", post(stop))
        .route("/api/sessions/{id}/respond", post(respond))
        .route(
            "/api/sessions/{id}/notifications",
            get(crate::notifications::session).post(crate::notifications::session),
        )
        .route(
            "/api/sessions/{id}/uploads",
            post(upload).layer(DefaultBodyLimit::max(crate::uploads::MAX_FILE_BYTES + 1)),
        )
        .route(
            "/api/sessions/{id}/uploads/{upload_id}/preview",
            get(upload_preview),
        )
        .route(
            "/api/sessions/{id}/uploads/{upload_id}/thumb",
            post(upload_thumbnail)
                .layer(DefaultBodyLimit::max(crate::uploads::MAX_THUMB_BYTES + 1)),
        )
        .route(
            "/api/sessions/{id}/images/{desktop_id}",
            get(upload_image_preview),
        )
        .route(
            "/api/sessions/{id}/desktop-images/{desktop_id}",
            get(codex_images::image),
        )
        .merge(crate::workspace::routes())
        .merge(client_accounts::routes())
        .route("/api/sessions/{id}/{action}", get(read).post(write))
        .merge(claude_control::routes())
        .merge(deepseek::routes())
        .route(
            "/api/desktop-sessions/deepseek/notifications",
            get(crate::notifications::deepseek_session)
                .post(crate::notifications::deepseek_session),
        )
        .route("/api/desktop-sessions/deepseek/list", get(deepseek::list))
        .route(
            "/api/desktop-sessions/deepseek/detail",
            get(deepseek::detail),
        )
        .route(
            "/api/desktop-sessions/deepseek/sync",
            get(history_sync::deepseek),
        )
        .route(
            "/api/desktop-sessions/deepseek/images/{id}",
            get(deepseek::image),
        )
        .route(
            "/api/desktop-sessions/antigravity/list",
            get(antigravity::list),
        )
        .route(
            "/api/desktop-sessions/antigravity/detail",
            get(antigravity::detail),
        )
        .route(
            "/api/desktop-sessions/antigravity/sync",
            get(history_sync::antigravity),
        )
        .route(
            "/api/desktop-sessions/antigravity/images/{id}",
            get(antigravity::image),
        )
        .merge(desktop_uploads::routes())
        .route(
            "/api/desktop-sessions/antigravity/catalog",
            get(antigravity::catalog),
        )
        .route(
            "/api/desktop-sessions/antigravity/side-chat",
            get(antigravity::side_chat::list),
        )
        .route(
            "/api/desktop-sessions/antigravity/create-side-chat",
            post(antigravity::side_chat::create),
        )
        .route(
            "/api/desktop-sessions/antigravity/resume",
            post(antigravity::resume),
        )
        .route(
            "/api/desktop-sessions/antigravity/settings",
            post(antigravity::settings),
        )
        .route(
            "/api/desktop-sessions/antigravity/compact",
            post(antigravity::compact),
        )
        .route(
            "/api/desktop-sessions/antigravity/send",
            post(antigravity::send),
        )
        .route(
            "/api/desktop-sessions/antigravity/queue-action",
            post(antigravity::queue_action),
        )
        .route(
            "/api/desktop-sessions/antigravity/access",
            get(antigravity::access_options).post(antigravity::set_access),
        )
        .route(
            "/api/desktop-sessions/antigravity/respond",
            post(antigravity::respond),
        )
        .route(
            "/api/desktop-sessions/antigravity/stop",
            post(antigravity::stop),
        )
        .route(
            "/api/desktop-sessions/antigravity/tasks",
            get(antigravity::tasks),
        )
        .route("/api/desktop-sessions/zcode/list", get(zcode::list))
        .route("/api/desktop-sessions/zcode/detail", get(zcode::detail))
        .route("/api/desktop-sessions/zcode/sync", get(history_sync::zcode))
        .route("/api/desktop-sessions/claude/list", get(claude_list))
        .route("/api/desktop-sessions/claude/detail", get(claude_detail))
        .route(
            "/api/desktop-sessions/claude/notifications",
            get(crate::notifications::claude_session).post(crate::notifications::claude_session),
        )
        .route(
            "/api/desktop-sessions/claude/sync",
            get(history_sync::claude),
        )
        .route(
            assets::VISUALIZE_SHELL_PATH,
            get(assets::visualize_shell).post(shell_method_not_allowed),
        )
        .route(
            assets::MERMAID_SHELL_PATH,
            get(assets::mermaid_shell).post(shell_method_not_allowed),
        )
        .route(
            assets::HTML_PREVIEW_SHELL_PATH,
            get(assets::html_preview_shell).post(shell_method_not_allowed),
        )
        .fallback(get(assets::get))
        .layer(DefaultBodyLimit::max(64 * 1024))
        .layer(middleware::from_fn_with_state(state.clone(), guard))
        .with_state(state)
}

async fn shell_method_not_allowed() -> Response {
    error(StatusCode::METHOD_NOT_ALLOWED, "请求方式无效")
}

async fn sessions_diagnostics(
    State(service): State<Shared>,
    Query(query): Query<DiagnosticsQuery>,
) -> Response {
    let remote_hosts = match service.codex.remote_hosts().await {
        Ok(hosts) => hosts,
        Err(_) => return error(StatusCode::SERVICE_UNAVAILABLE, "无法读取 SSH 主机登记"),
    };
    let remote_host_count = remote_hosts.len();
    let local = match tokio::time::timeout(
        Duration::from_secs(12),
        service.codex.discovery_diagnostics(query.thread),
    )
    .await
    {
        Ok(Ok(report)) => report,
        _ => DiscoveryDiagnostics::unavailable(
            DiscoveryPhase::Store,
            DiscoveryReason::StoreReadFailed,
        ),
    };
    let mut hosts = vec![DiagnosticsHost {
        host: "local".into(),
        diagnostics: local,
    }];

    let mut pending = remote_hosts
        .into_iter()
        .enumerate()
        .map(|(index, host)| (index, host.host_id, host.alias));
    let mut tasks = tokio::task::JoinSet::new();
    for _ in 0..4 {
        let Some((index, host_id, alias)) = pending.next() else {
            break;
        };
        let service = service.clone();
        let thread = query.thread;
        tasks.spawn(async move {
            inspect_remote_diagnostics(service, index, host_id, alias, thread).await
        });
    }
    let mut remote_reports = Vec::with_capacity(remote_host_count);
    while let Some(result) = tasks.join_next().await {
        if let Ok(report) = result {
            remote_reports.push(report);
        }
        if let Some((index, host_id, alias)) = pending.next() {
            let service = service.clone();
            let thread = query.thread;
            tasks.spawn(async move {
                inspect_remote_diagnostics(service, index, host_id, alias, thread).await
            });
        }
    }
    remote_reports.sort_by_key(|(index, _)| *index);
    hosts.extend(remote_reports.into_iter().map(|(_, host)| host));

    let generated_at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or_default();
    let envelope = DiagnosticsEnvelope {
        schema_version: 1,
        generated_at,
        remote_host_count,
        hosts,
    };
    let mut response = Json(envelope).into_response();
    response.headers_mut().insert(
        header::CONTENT_DISPOSITION,
        header::HeaderValue::from_static("attachment; filename=\"codex-session-diagnostics.json\""),
    );
    response
}

pub(crate) fn error(status: StatusCode, message: &str) -> Response {
    (status, Json(json!({"error":message}))).into_response()
}

#[derive(Clone)]
struct TransferOwner(String);

struct TransferContext {
    owner: String,
    provider: String,
    host: String,
    session_id: String,
    title: String,
    method: String,
    host_label: String,
    reused_bytes: u64,
    sync: bool,
}

impl TransferContext {
    fn from_request(method: &Method, uri: &axum::http::Uri, owner: &str) -> Option<Self> {
        if method != Method::GET {
            return None;
        }
        let Query(query) = Query::<HashMap<String, String>>::try_from_uri(uri).ok()?;
        let path = uri.path();
        if let Some(rest) = path.strip_prefix("/api/sessions/") {
            let id = rest.split('/').next()?;
            let session_id = Uuid::parse_str(id).ok()?.to_string();
            return Some(Self {
                owner: owner.to_owned(),
                provider: "codex".into(),
                host: query.get("host").cloned().unwrap_or_else(|| "local".into()),
                session_id,
                title: String::new(),
                method: String::new(),
                host_label: String::new(),
                reused_bytes: 0,
                sync: path.ends_with("/sync"),
            });
        }
        let rest = path.strip_prefix("/api/desktop-sessions/")?;
        let provider = rest.split('/').next()?;
        let session_id = query.get("sessionId")?.clone();
        if session_id.is_empty() {
            return None;
        }
        Some(Self {
            owner: owner.to_owned(),
            provider: query
                .get("entry")
                .filter(|entry| !entry.is_empty())
                .cloned()
                .unwrap_or_else(|| provider.to_owned()),
            host: "local".into(),
            session_id,
            title: String::new(),
            method: String::new(),
            host_label: String::new(),
            reused_bytes: 0,
            sync: path.ends_with("/sync"),
        })
    }

    fn read_metadata(&mut self, bytes: &[u8]) {
        let Ok(value) = serde_json::from_slice::<Value>(bytes) else {
            return;
        };
        if self.sync {
            self.reused_bytes = value
                .get("reusedBytes")
                .and_then(Value::as_u64)
                .unwrap_or_default();
        }
        for view in [value.get("session"), value.get("meta"), Some(&value)]
            .into_iter()
            .flatten()
        {
            if self.title.is_empty()
                && let Some(title) = view.get("title").and_then(Value::as_str)
            {
                self.title = title.to_owned();
            }
            if self.host_label.is_empty() {
                let label = view
                    .get("hostLabel")
                    .and_then(Value::as_str)
                    .filter(|label| !label.is_empty())
                    .or_else(|| view.get("host").and_then(Value::as_str));
                if let Some(label) = label {
                    self.host_label = label.to_owned();
                }
            }
            if self.method.is_empty() {
                let sources = [
                    view.get("backend").and_then(Value::as_str),
                    view.get("access")
                        .and_then(|access| access.get("source"))
                        .and_then(Value::as_str),
                    view.get("mode").and_then(Value::as_str),
                ];
                if let Some(source) = sources.into_iter().flatten().find(|source| {
                    matches!(
                        *source,
                        "app" | "desktop" | "cli" | "ide" | "code" | "cowork"
                    )
                }) {
                    self.method = if source == "desktop" {
                        "app".into()
                    } else {
                        source.into()
                    };
                }
            }
        }
    }

    fn record(self, bytes: u64) -> TransferUsageRecord {
        TransferUsageRecord {
            owner: self.owner,
            provider: self.provider,
            host: self.host,
            session_id: self.session_id,
            title: self.title,
            bytes,
            method: self.method,
            host_label: self.host_label,
            reused_bytes: self.reused_bytes,
        }
    }
}

struct TransferMeter {
    context: TransferContext,
    auth: Arc<Auth>,
    bytes: u64,
    metadata: Option<Vec<u8>>,
    failed: bool,
}

fn meter_response(response: Response, auth: Arc<Auth>, context: TransferContext) -> Response {
    if !response.status().is_success() {
        return response;
    }
    let captures_json = response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.starts_with("application/json"));
    let (parts, body) = response.into_parts();
    let meter = TransferMeter {
        context,
        auth,
        bytes: 0,
        metadata: captures_json.then(Vec::new),
        failed: false,
    };
    let stream = stream::unfold((body, meter), |(mut body, mut meter)| async move {
        match body.frame().await {
            Some(Ok(frame)) => {
                if let Some(bytes) = frame.data_ref() {
                    meter.bytes = meter.bytes.saturating_add(bytes.len() as u64);
                    if let Some(metadata) = &mut meter.metadata {
                        if metadata.len().saturating_add(bytes.len()) <= 1024 * 1024 {
                            metadata.extend_from_slice(bytes);
                        } else {
                            meter.metadata = None;
                        }
                    }
                }
                Some((Ok(frame), (body, meter)))
            }
            Some(Err(error)) => {
                meter.failed = true;
                Some((Err(error), (body, meter)))
            }
            None => {
                if !meter.failed && meter.bytes > 0 {
                    if let Some(metadata) = meter.metadata.as_deref() {
                        meter.context.read_metadata(metadata);
                    }
                    let record = meter.context.record(meter.bytes);
                    let auth = meter.auth.clone();
                    if let Err(error) =
                        tokio::task::spawn_blocking(move || auth.record_transfer(&record)).await
                    {
                        eprintln!("无法记录 HTTP 会话传输用量：{error}");
                    }
                }
                None
            }
        }
    });
    Response::from_parts(parts, Body::new(StreamBody::new(stream)))
}

async fn guard(State(service): State<Shared>, request: Request, next: Next) -> Response {
    let mut response = guarded(&service, request, next).await;
    if service.secure_transport() {
        let headers = response.headers_mut();
        headers.insert(
            "x-cmb-instance",
            service.instance.simple().to_string().parse().unwrap(),
        );
        headers.insert("x-cmb-clock", service.auth.proof_clock().into());
        for (name, cookie) in headers.iter_mut() {
            if name == header::SET_COOKIE
                && let Ok(value) = cookie.to_str()
            {
                *cookie = format!("{value}; Secure").parse().unwrap();
            }
        }
    }
    response
}

async fn guarded(service: &Shared, request: Request, next: Next) -> Response {
    let peer = request
        .extensions()
        .get::<ConnectInfo<std::net::SocketAddr>>()
        .map(|info| info.0.ip())
        .or_else(|| {
            request
                .extensions()
                .get::<ConnectInfo<crate::lan::LanPeer>>()
                .map(|info| info.0.address.ip())
        })
        .unwrap_or(IpAddr::V4(std::net::Ipv4Addr::LOCALHOST));
    let peer = bridge_domain::normalize_ip(peer);
    let mut request = request;
    request
        .extensions_mut()
        .insert(RequestClient { address: peer });
    let headers = request.headers();
    let host = headers
        .get(header::HOST)
        .and_then(|host| host.to_str().ok());
    let write = !matches!(*request.method(), Method::GET | Method::HEAD);
    let origin = headers.get(header::ORIGIN);
    if headers.get_all(header::HOST).iter().count() != 1
        || headers.get_all(header::ORIGIN).iter().count() > 1
        || headers.get_all(header::COOKIE).iter().count() > 1
        || headers.get_all("x-csrf-token").iter().count() > 1
        || !service.secure_transport() && !peer.is_loopback()
        || request.uri().authority().is_some()
        || request.uri().scheme().is_some()
        || host != service.origin.split_once("://").map(|(_, value)| value)
        || (write || origin.is_some())
            && origin.and_then(|value| value.to_str().ok()) != Some(&service.origin)
    {
        return apply_security_headers(
            &service.origin,
            true,
            error(StatusCode::FORBIDDEN, "不允许的请求来源"),
        );
    }
    let path = request.uri().path().to_owned();
    let harness =
        cfg!(target_os = "linux") && (path == "/harness" || path.starts_with("/harness/"));
    if headers
        .get("sec-fetch-site")
        .and_then(|value| value.to_str().ok())
        == Some("cross-site")
    {
        let sec_fetch_mode = headers
            .get("sec-fetch-mode")
            .and_then(|value| value.to_str().ok());
        let sec_fetch_dest = headers
            .get("sec-fetch-dest")
            .and_then(|value| value.to_str().ok());
        let homepage_navigation = !write
            && *request.method() == Method::GET
            && (path == "/" || (harness && matches!(path.as_str(), "/harness" | "/harness/")))
            && sec_fetch_mode == Some("navigate")
            && sec_fetch_dest == Some("document");
        let renderer_script =
            assets::is_public_renderer_script(&path, request.method().as_str(), sec_fetch_dest);
        if !(homepage_navigation || renderer_script) {
            return apply_security_headers(
                &service.origin,
                true,
                error(StatusCode::FORBIDDEN, "不允许跨站请求"),
            );
        }
    }
    let is_api = path == "/api" || path.starts_with("/api/");
    let is_protected_shell = matches!(
        path.as_str(),
        assets::VISUALIZE_SHELL_PATH | assets::MERMAID_SHELL_PATH | assets::HTML_PREVIEW_SHELL_PATH
    );
    let requires_auth = (is_api
        && !matches!(
            path.as_str(),
            "/api/health" | "/api/auth" | "/api/login" | "/api/pair" | "/api/connection/prove"
        ))
        || is_protected_shell
        || harness;
    if requires_auth && !service.auth.permitted(peer) {
        return apply_security_headers(
            &service.origin,
            true,
            error(StatusCode::FORBIDDEN, "此 IP 不允许访问网关"),
        );
    }
    let device = service.auth.inspect_device(
        &mut request,
        service.instance,
        &service.origin,
        peer,
        !service.secure_transport(),
    );
    if service.secure_transport()
        && matches!(path.as_str(), "/api/login" | "/api/pair")
        && device.key.is_none()
    {
        return apply_security_headers(
            &service.origin,
            true,
            error(StatusCode::FORBIDDEN, "请更新手机 App 或刷新页面后再登录"),
        );
    }
    request.extensions_mut().insert(device);
    let headers = request.headers();
    if requires_auth {
        // The official client can only send its browser Origin, never a Bridge
        // CSRF token. Keep this exception inside the private mount. All other
        // Bridge mutations still need both Origin and the session token.
        if harness && headers.contains_key(header::UPGRADE) && !headers.contains_key(header::ORIGIN)
        {
            return apply_security_headers(
                &service.origin,
                true,
                error(StatusCode::FORBIDDEN, "不允许的请求来源"),
            );
        }
        let Some((owner, session)) = service.auth.session_identity(headers) else {
            if harness
                && *request.method() == Method::GET
                && !headers.contains_key(header::UPGRADE)
                && matches!(path.as_str(), "/harness" | "/harness/")
            {
                return apply_security_headers(
                    &service.origin,
                    true,
                    axum::response::Redirect::to("/?open=harness").into_response(),
                );
            }
            return apply_security_headers(
                &service.origin,
                true,
                error(StatusCode::UNAUTHORIZED, "请登录"),
            );
        };
        if write
            && !harness
            && !headers
                .get("x-csrf-token")
                .is_some_and(|token| bool::from(session.csrf.as_bytes().ct_eq(token.as_bytes())))
        {
            return apply_security_headers(
                &service.origin,
                true,
                error(StatusCode::FORBIDDEN, "登录验证无效"),
            );
        }
        if !write {
            request.extensions_mut().insert(TransferOwner(owner));
        }
    }
    let meter = if !write {
        request
            .extensions()
            .get::<TransferOwner>()
            .and_then(|owner| {
                TransferContext::from_request(request.method(), request.uri(), &owner.0)
            })
    } else {
        None
    };
    let Some(mut response) = service
        .shutdown
        .run_until_cancelled(next.run(request))
        .await
    else {
        return apply_security_headers(
            &service.origin,
            true,
            error(StatusCode::SERVICE_UNAVAILABLE, "网关正在停止"),
        );
    };
    if let Some(context) = meter {
        response = meter_response(response, service.auth.clone(), context);
    }
    apply_security_headers(&service.origin, is_api || harness, response)
}

fn apply_security_headers(origin: &str, force_no_store: bool, mut response: Response) -> Response {
    if response.status() == StatusCode::SWITCHING_PROTOCOLS {
        return response;
    }
    let status = response.status();
    let headers = response.headers_mut();
    if status == StatusCode::NOT_MODIFIED {
        headers.remove(header::CONTENT_LENGTH);
    }
    if force_no_store || !headers.contains_key(header::CACHE_CONTROL) {
        headers.insert(
            header::CACHE_CONTROL,
            header::HeaderValue::from_static("no-store"),
        );
    }
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        header::HeaderValue::from_static("nosniff"),
    );
    if !headers.contains_key(header::X_FRAME_OPTIONS) {
        headers.insert(
            header::X_FRAME_OPTIONS,
            header::HeaderValue::from_static("DENY"),
        );
    }
    headers.insert(
        header::REFERRER_POLICY,
        header::HeaderValue::from_static("no-referrer"),
    );
    headers.insert(
        header::HeaderName::from_static("permissions-policy"),
        header::HeaderValue::from_static("camera=(), microphone=(), geolocation=()"),
    );
    if !headers.contains_key(header::CONTENT_SECURITY_POLICY)
        && let Ok(csp) = header::HeaderValue::from_str(&assets::page_csp(origin, None))
    {
        headers.insert(header::CONTENT_SECURITY_POLICY, csp);
    }
    if status == StatusCode::NOT_MODIFIED {
        headers.remove(header::CONTENT_LENGTH);
    }
    response
}

async fn health(
    State(service): State<Shared>,
    Extension(client): Extension<RequestClient>,
    headers: HeaderMap,
) -> Response {
    let host = headers
        .get(header::HOST)
        .and_then(|value| value.to_str().ok());
    if !client.address.is_loopback()
        || host != service.origin.strip_prefix("http://")
        || headers.contains_key(header::ORIGIN)
        || headers
            .get("sec-fetch-site")
            .and_then(|value| value.to_str().ok())
            == Some("cross-site")
    {
        return error(StatusCode::FORBIDDEN, "仅允许本机状态检查");
    }
    Json(json!({
        "service":"codex-mobile-bridge",
        "instanceId":service.instance,
        "notifications":true
    }))
    .into_response()
}

async fn auth(
    State(service): State<Shared>,
    headers: HeaderMap,
    Extension(client): Extension<RequestClient>,
    Extension(device): Extension<crate::auth::DeviceRequest>,
) -> Response {
    let session = service.auth.session(&headers);
    let codex_enabled = service
        .codex_enabled
        .load(std::sync::atomic::Ordering::Acquire)
        || service
            .wsl_targets
            .list()
            .is_ok_and(|targets| targets.iter().any(|target| target.enabled));
    let mut data = json!({"authenticated":session.is_some(),"csrf":null,"uiLanguage":service.profile.language,
        "trustedDevice":false,"instanceId":service.instance,"loginStatus":service.auth.login_status_for(client.address),"cookieName":service.auth.cookie,
        "notifications":true,"passwordless":false,"transport":"sse"});
    if service.secure_transport() {
        data["deviceProof"] = json!({"version":1,"instance":service.instance.simple().to_string(),"clock":service.auth.proof_clock()});
    }
    if let Some(session) = session {
        if session.trusted_device && service.secure_transport() {
            match service.auth.mobile_routes(&headers, &service.display_id) {
                Ok(Some(routes)) => data["mobileRoutes"] = routes,
                Ok(None) => {}
                Err(_) => return error(StatusCode::SERVICE_UNAVAILABLE, "无法保存手机信道状态"),
            }
        }
        #[cfg(target_os = "linux")]
        if service.harness.running() {
            data["harnessWeb"] = json!(true);
        }
        data["enabledClients"] = if codex_enabled {
            json!(["codex"])
        } else {
            json!([])
        };
        if service.claude.available() || claude_ssh::available(&service).await {
            data["enabledClients"]
                .as_array_mut()
                .unwrap()
                .push(json!("claude"));
        }
        if service.deepseek.current().is_some() {
            data["enabledClients"]
                .as_array_mut()
                .unwrap()
                .push(json!("deepseek"));
        }
        if service.antigravity.current().is_some() {
            data["enabledClients"]
                .as_array_mut()
                .unwrap()
                .push(json!("antigravity"));
        }
        if service.zcode.current().is_some() {
            data["enabledClients"]
                .as_array_mut()
                .unwrap()
                .push(json!("zcode"));
        }
        data["updateTopics"] = json!([
            "list",
            "session",
            "activity",
            "clients",
            "display-preferences"
        ]);
        data["displayPreferences"] =
            json!({"version":1,"gatewayId":service.display_id,"sync":true,"sessionLists":true});
        #[cfg(target_os = "linux")]
        let machine = bridge_platform::local_archive_domain().ok();
        #[cfg(not(target_os = "linux"))]
        let machine: Option<String> = None;
        let machine_id = machine
            .as_deref()
            .and_then(|domain| domain.strip_prefix("linux:"));
        data["sessionSync"] = json!(bridge_storage::session_transfer::session_sync_namespace(
            Some(&service.profile_root),
            machine_id,
            &service.auth.cookie,
            &service.profile.username,
        ));
        data["draftIdentity"] = json!(bridge_storage::session_transfer::draft_identity(&[
            "gateway",
            &service.auth.cookie,
            &service.profile.username,
        ]));
        data["listCacheIdentity"] = json!(hex::encode(Sha256::digest(
            format!("{}\0{}", service.instance, session.csrf).as_bytes(),
        )));
        data["csrf"] = json!(session.csrf);
        data["trustedDevice"] = json!(session.trusted_device);
        data["computer"] = json!({"platform":std::env::consts::OS});
        let mut response = Json(data).into_response();
        service
            .auth
            .migrate_cookie(&headers, response.headers_mut());
        response
    } else {
        data["authStatus"] = json!(if device.rejected {
            "unknownRejected"
        } else {
            "anonymous"
        });
        if let Some(code) = device.confirmation {
            data["authStatus"] = json!("confirmationPending");
            data["deviceConfirmation"] = json!(code);
        }
        Json(data).into_response()
    }
}

async fn session_transfers(State(service): State<Shared>, headers: HeaderMap) -> Response {
    match service.auth.transfer_summary(&headers) {
        Ok(summary) => Json(summary).into_response(),
        Err(message) if message == "请登录" => error(StatusCode::UNAUTHORIZED, &message),
        Err(message) => error(StatusCode::SERVICE_UNAVAILABLE, &message),
    }
}

fn authorize(
    service: &Gateway,
    headers: &HeaderMap,
    proof: Result<LoginProof<'_>, LoginFailure>,
    address: IpAddr,
    device: crate::auth::DeviceRequest,
) -> Response {
    match proof.and_then(|proof| service.auth.create_bound(headers, service.profile.session_hours, address, proof, device.key)) {
        Ok((cookie, csrf)) => ([(header::SET_COOKIE, cookie)], Json(json!({"csrf":csrf}))).into_response(),
        Err(LoginFailure::Denied) => (
            StatusCode::UNAUTHORIZED,
            Json(json!({"error":"登录失败或已过期","loginStatus":service.auth.login_status_for(address)})),
        ).into_response(),
        Err(LoginFailure::PairLimited) => error(StatusCode::TOO_MANY_REQUESTS, "配对尝试次数过多，请 5 分钟后再试"),
        Err(LoginFailure::Full) => error(StatusCode::TOO_MANY_REQUESTS, "登录连接已达上限"),
        Err(LoginFailure::Storage) => error(StatusCode::SERVICE_UNAVAILABLE, "无法安全保存登录状态"),
    }
}

#[derive(Deserialize)]
struct Credentials {
    username: String,
    password: String,
}

async fn login(
    State(service): State<Shared>,
    headers: HeaderMap,
    Extension(client): Extension<RequestClient>,
    Extension(device): Extension<crate::auth::DeviceRequest>,
    Json(input): Json<Credentials>,
) -> Response {
    let proof = match service
        .auth
        .password(
            service.profile.clone(),
            input.username,
            input.password,
            client.address,
        )
        .await
    {
        Ok(true) => Ok(LoginProof::VerifiedPassword),
        Ok(false) => Err(LoginFailure::Denied),
        Err(_) => Err(LoginFailure::Storage),
    };
    authorize(&service, &headers, proof, client.address, device)
}

#[derive(Deserialize)]
struct Pair {
    token: String,
}

async fn pair(
    State(service): State<Shared>,
    headers: HeaderMap,
    Extension(client): Extension<RequestClient>,
    Extension(device): Extension<crate::auth::DeviceRequest>,
    Json(input): Json<Pair>,
) -> Response {
    authorize(
        &service,
        &headers,
        Ok(LoginProof::Pair {
            token: &input.token,
            origin: &service.origin,
        }),
        client.address,
        device,
    )
}

async fn logout(State(service): State<Shared>, headers: HeaderMap) -> Response {
    if service.auth.logout(&headers).is_err() {
        return error(StatusCode::SERVICE_UNAVAILABLE, "无法安全保存登录状态");
    }
    (
        [(header::SET_COOKIE, service.auth.header(""))],
        Json(json!({})),
    )
        .into_response()
}

async fn clients(State(service): State<Shared>) -> Json<Value> {
    Json(client_inventory(&service).await)
}

pub(crate) async fn client_inventory(service: &Gateway) -> Value {
    let mut entries = Vec::new();
    let wsl_supported = has_wsl_support(service);
    let manage_enabled = service.local_management;
    let desktop_enabled = service
        .codex_enabled
        .load(std::sync::atomic::Ordering::Acquire);
    let local_claude = service.claude.available();
    let claude_available = local_claude || claude_ssh::available(service).await;
    let claude_create = local_claude && service.claude_controls.available(service);
    let mut wsl_enabled = false;
    entries.push(json!({
        "id":"desktop",
        "kind":"desktop",
        "name":"Codex",
        "enabled":desktop_enabled,
        "configured":true,
        "selectable":true,
        "manageEnabled":manage_enabled,
        "connected":false,
        "running":false,
        "canQuitDesktop":false,
        "toggleBehavior":"enable-only"
    }));
    if wsl_supported {
        let running = service.wsl_inventory.running_distributions().await.ok();
        if let Ok(targets) = service.wsl_targets.list() {
            wsl_enabled = targets.iter().any(|target| target.enabled);
            entries.extend(targets.into_iter().map(|target| {
                json!({
                    "id": target.id,
                    "label": target.label,
                    "name": target.label,
                    "kind": "wsl-cli",
                    "distribution": target.distribution,
                    "enabled": target.enabled,
                    "configured": true,
                    "selectable": true,
                    "manageEnabled": manage_enabled,
                    "running": running.as_ref().map(|rows| rows.iter().any(|row| row == &target.distribution)),
                    "connected": false,
                    "canQuitDesktop": false,
                    "accessManagement": "external"
                })
            }));
        }
    }
    let mut inventory = json!({"clients":[
        {"id":"codex","name":"Codex","enabled":desktop_enabled || wsl_enabled,"desktopEnabled":desktop_enabled,"manageEnabled":manage_enabled,"connected":false,"running":false,"readOnly":true,"entries":entries},
        {"id":"claude","name":"Claude Code","enabled":claude_available,"configured":claude_available,"selectable":true,"manageEnabled":false,"connected":false,"running":false,"readOnly":true,"historyAvailable":claude_available,"cliAvailable":claude_available,"capabilities":{"create":claude_create},"connectionState":if claude_available {"history-only"} else {"unsupported"},"setupStatus":if claude_available {"history-only"} else {"unsupported"}}
    ],"gatewayRunning":true,"wslSupported":wsl_supported,"wslManagementAvailable":manage_enabled && wsl_supported});
    if service.deepseek.current().is_some() || (manage_enabled && service.deepseek.configured()) {
        inventory["clients"]
            .as_array_mut()
            .unwrap()
            .push(deepseek::client(service));
    }
    if service.antigravity.current().is_some()
        || (manage_enabled && service.antigravity.configured())
    {
        inventory["clients"]
            .as_array_mut()
            .unwrap()
            .push(antigravity::client(service));
    }
    if service.zcode.current().is_some() || (manage_enabled && service.zcode.configured()) {
        inventory["clients"]
            .as_array_mut()
            .unwrap()
            .push(zcode::client(service));
    }
    inventory
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ClientAction {
    action: Option<String>,
    provider: Option<String>,
    enabled: Option<bool>,
    quit_desktop: Option<bool>,
    distribution: Option<String>,
    user: Option<String>,
    home: Option<String>,
    label: Option<String>,
}

async fn client_action(State(service): State<Shared>, Json(input): Json<ClientAction>) -> Response {
    if !service.local_management {
        return error(StatusCode::FORBIDDEN, "请从本机登录网关管理客户端接入");
    }

    if let Some(action) = input.action.as_deref() {
        match action {
            "scan-wsl" => {
                if input.provider.is_some()
                    || input.enabled.is_some()
                    || input.quit_desktop.is_some()
                    || input.distribution.is_some()
                    || input.user.is_some()
                    || input.home.is_some()
                    || input.label.is_some()
                {
                    return error(StatusCode::BAD_REQUEST, "WSL 扫描请求包含不支持的字段");
                }
                if !has_wsl_support(&service) {
                    return error(
                        StatusCode::NOT_IMPLEMENTED,
                        "当前安装包未提供 WSL Rust 远端助手",
                    );
                }
                return scan_wsl_response(service.wsl_inventory.running_distributions().await);
            }
            "register-wsl" => {
                if input.provider.is_some()
                    || input.enabled.is_some()
                    || input.quit_desktop.is_some()
                {
                    return error(StatusCode::BAD_REQUEST, "WSL 登记请求包含不支持的字段");
                }
                return register_wsl(service, input).await;
            }
            _ => return error(StatusCode::BAD_REQUEST, "不支持的客户端操作"),
        }
    }

    let (Some(provider), Some(enabled)) = (input.provider.as_deref(), input.enabled) else {
        return error(StatusCode::BAD_REQUEST, "客户端操作字段不完整");
    };
    if input.distribution.is_some()
        || input.user.is_some()
        || input.home.is_some()
        || input.label.is_some()
    {
        return error(StatusCode::BAD_REQUEST, "客户端开关请求包含不支持的字段");
    }
    if provider == "codex" {
        if input.quit_desktop.unwrap_or(false) {
            return error(StatusCode::BAD_REQUEST, "Rust 网关不会退出本机 Codex 应用");
        }
        return set_codex_enabled(service, enabled).await;
    }
    if input.quit_desktop.unwrap_or(false) {
        return error(StatusCode::BAD_REQUEST, "此入口不支持退出本机应用");
    }
    if provider == "deepseek" {
        let mut samples = service.deepseek_controls.samples.write().await;
        let _guard = service.deepseek_controls.dispatch.lock().await;
        if service
            .deepseek
            .set_enabled(&service, enabled)
            .await
            .is_err()
        {
            return error(
                StatusCode::SERVICE_UNAVAILABLE,
                "无法核验或保存 Harness 档案，请检查插件是否已加载",
            );
        }
        if !enabled {
            service.deepseek_controls.clear();
            *samples = Default::default();
        }
        service.mobile_events.notify_changed();
        drop(_guard);
        drop(samples);
        return clients(State(service)).await.into_response();
    }
    if provider == "antigravity" {
        let _guard = service.antigravity_controls.dispatch.write().await;
        if service
            .antigravity
            .set_enabled(&service, enabled)
            .await
            .is_err()
        {
            return error(
                StatusCode::SERVICE_UNAVAILABLE,
                "无法核验或保存 Antigravity 入口状态",
            );
        }
        if !enabled {
            service.antigravity_controls.clear();
            service.antigravity_controls.reset_hooks().await;
        }
        drop(_guard);
        return clients(State(service)).await.into_response();
    }
    if provider == "zcode" {
        if service.set_zcode_enabled(enabled).await.is_err() {
            return error(
                StatusCode::SERVICE_UNAVAILABLE,
                "无法核验或保存 ZCode 入口状态",
            );
        }
        return clients(State(service)).await.into_response();
    }
    set_wsl_enabled(service, provider, enabled).await
}

async fn set_codex_enabled(service: Shared, enabled: bool) -> Response {
    if service.set_codex_enabled(enabled).await.is_err() {
        return error(
            StatusCode::SERVICE_UNAVAILABLE,
            "无法保存本机 Codex 入口状态",
        );
    }
    clients(State(service)).await.into_response()
}

fn has_wsl_support(service: &Gateway) -> bool {
    service.wsl_inventory.supported() && service.wsl_remote_library_factory.is_some()
}

fn scan_wsl_response(result: anyhow::Result<Vec<String>>) -> Response {
    match result {
        Ok(distributions) => {
            Json(json!({"distributions":distributions,"wslSupported":true})).into_response()
        }
        Err(_) => error(StatusCode::SERVICE_UNAVAILABLE, "WSL 状态暂未确认"),
    }
}

async fn register_wsl(service: Shared, input: ClientAction) -> Response {
    if !has_wsl_support(&service) {
        return error(
            StatusCode::NOT_IMPLEMENTED,
            "当前平台不支持 WSL Rust 远端助手",
        );
    }
    let (Some(distribution), Some(user), Some(home), Some(label)) =
        (input.distribution, input.user, input.home, input.label)
    else {
        return error(StatusCode::BAD_REQUEST, "WSL 目标登记字段不完整");
    };
    if bridge_storage::wsl_target_id(&distribution, &user, &home).is_err()
        || label.trim().is_empty()
        || label.trim() != label
        || label.chars().count() > 80
        || label.chars().any(char::is_control)
    {
        return error(StatusCode::BAD_REQUEST, "WSL 目标身份或名称无效");
    }
    if let Err(response) = verify_wsl_target(&service, &distribution, &user, &home).await {
        return response;
    }
    if service
        .wsl_targets
        .register(&distribution, &user, &home, &label)
        .is_err()
    {
        return error(StatusCode::BAD_REQUEST, "WSL 目标登记无效或已存在冲突");
    }
    clients(State(service)).await.into_response()
}

async fn set_wsl_enabled(service: Shared, id: &str, enabled: bool) -> Response {
    if !has_wsl_support(&service) {
        return error(
            StatusCode::NOT_IMPLEMENTED,
            "当前平台不支持 WSL Rust 远端助手",
        );
    }
    let targets = match service.wsl_targets.list() {
        Ok(targets) => targets,
        Err(_) => return error(StatusCode::SERVICE_UNAVAILABLE, "无法读取 WSL 目标登记"),
    };
    let Some(target) = targets.into_iter().find(|target| target.id == id) else {
        return error(StatusCode::BAD_REQUEST, "未知的 WSL 目标");
    };
    if target.enabled == enabled {
        return clients(State(service)).await.into_response();
    }
    if enabled
        && let Err(response) = verify_wsl_target(
            &service,
            &target.distribution,
            &target.user,
            &target.codex_home,
        )
        .await
    {
        return response;
    }
    if service.wsl_targets.set_enabled(id, enabled).is_err() {
        return error(StatusCode::SERVICE_UNAVAILABLE, "无法保存 WSL 目标状态");
    }
    clients(State(service)).await.into_response()
}

async fn verify_wsl_target(
    service: &Gateway,
    distribution: &str,
    user: &str,
    home: &str,
) -> Result<(), Response> {
    let running = service
        .wsl_inventory
        .running_distributions()
        .await
        .map_err(|_| error(StatusCode::SERVICE_UNAVAILABLE, "WSL 状态暂未确认"))?;
    if !running.iter().any(|candidate| candidate == distribution) {
        return Err(error(
            StatusCode::SERVICE_UNAVAILABLE,
            "WSL 发行版未运行或状态暂未确认",
        ));
    }
    let Some(factory) = service.wsl_remote_library_factory.as_ref() else {
        return Err(error(
            StatusCode::NOT_IMPLEMENTED,
            "当前安装包未提供 WSL Rust 远端助手",
        ));
    };
    let permit = service
        .remote_slots
        .clone()
        .try_acquire_owned()
        .map_err(|_| error(StatusCode::SERVICE_UNAVAILABLE, "WSL 读取繁忙，请稍后重试"))?;
    let library = factory
        .open_wsl(distribution, user, home)
        .map_err(|_| error(StatusCode::BAD_REQUEST, "WSL 目标身份无效"))?;
    let verified =
        tokio::time::timeout(Duration::from_secs(35), library.list(Search::default())).await;
    drop(permit);
    if !matches!(verified, Ok(Ok(_))) {
        return Err(error(
            StatusCode::SERVICE_UNAVAILABLE,
            "无法读取已登记 WSL 配置目录",
        ));
    }
    Ok(())
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Options {
    host: Option<String>,
    scope: Option<String>,
    order: Option<String>,
    entry: Option<String>,
    q: String,
    kind: Option<String>,
    source: Option<String>,
    archived: bool,
    offset: u32,
    refresh: bool,
    before: Option<String>,
    limit: Option<usize>,
    epoch: Option<String>,
    after: Option<i64>,
    key: Option<String>,
    version: Option<String>,
    name: Option<String>,
    variant: Option<String>,
    download: Option<String>,
    width: Option<u32>,
    height: Option<u32>,
}

struct RemoteLibrary {
    host_id: String,
    read_scope: String,
    library: Arc<dyn bridge_app::RemoteLibrary>,
    wsl: bool,
    writer: Option<Arc<dyn bridge_app::RemoteWriter>>,
    _permit: tokio::sync::OwnedSemaphorePermit,
}

impl Options {
    fn local(&self) -> bool {
        matches!(self.host.as_deref(), None | Some("local"))
            && matches!(self.entry.as_deref(), None | Some("desktop"))
    }
}

async fn remote_library(
    service: &Gateway,
    options: &Options,
) -> Result<Option<RemoteLibrary>, Response> {
    let Some(host_id) = options.host.as_deref() else {
        return Ok(None);
    };
    if host_id == "local" {
        return Ok(None);
    }
    if let Some(entry) = options.entry.as_deref()
        && !matches!(entry, "desktop" | "cli")
    {
        return Err(error(StatusCode::BAD_REQUEST, "未知远端接入类型"));
    }
    if host_id.starts_with("wsl:") {
        return Ok(Some(registered_wsl_library(service, host_id).await?));
    }
    Ok(Some(registered_remote_library(service, host_id).await?))
}

async fn registered_remote_library(
    service: &Gateway,
    host_id: &str,
) -> Result<RemoteLibrary, Response> {
    let hosts = service
        .codex
        .remote_hosts()
        .await
        .map_err(|_| error(StatusCode::SERVICE_UNAVAILABLE, "无法读取 SSH 主机登记"))?;
    let Some(host) = hosts.into_iter().find(|host| host.host_id == host_id) else {
        return Err(error(StatusCode::BAD_REQUEST, "未知主机"));
    };
    open_remote_library(service, &host.host_id, &host.alias)
}

fn open_remote_library(
    service: &Gateway,
    host_id: &str,
    alias: &str,
) -> Result<RemoteLibrary, Response> {
    let Some(factory) = service.remote_library_factory.as_ref() else {
        return Err(error(
            StatusCode::NOT_IMPLEMENTED,
            "当前安装包未提供经摘要核验的 Rust 远端助手",
        ));
    };
    let permit = service
        .remote_slots
        .clone()
        .try_acquire_owned()
        .map_err(|_| error(StatusCode::SERVICE_UNAVAILABLE, "远端读取繁忙，请稍后重试"))?;
    let library = factory
        .open(alias)
        .map_err(|_| error(StatusCode::SERVICE_UNAVAILABLE, "无法准备 Rust 远端读取器"))?;
    Ok(RemoteLibrary {
        host_id: host_id.to_owned(),
        read_scope: alias.to_owned(),
        library,
        wsl: false,
        writer: None,
        _permit: permit,
    })
}

async fn registered_wsl_library(
    service: &Gateway,
    host_id: &str,
) -> Result<RemoteLibrary, Response> {
    if !service.wsl_inventory.supported() {
        return Err(error(StatusCode::NOT_IMPLEMENTED, "当前平台不支持 WSL"));
    }
    let running = service
        .wsl_inventory
        .running_distributions()
        .await
        .map_err(|_| error(StatusCode::SERVICE_UNAVAILABLE, "WSL 状态暂未确认"))?;
    let Some(target) = service
        .wsl_targets
        .get(host_id)
        .map_err(|_| error(StatusCode::SERVICE_UNAVAILABLE, "无法读取 WSL 目标登记"))?
    else {
        return Err(error(StatusCode::BAD_REQUEST, "未知或已停用的 WSL 目标"));
    };
    if !running
        .iter()
        .any(|candidate| candidate == &target.distribution)
    {
        return Err(error(
            StatusCode::SERVICE_UNAVAILABLE,
            "WSL 发行版未运行或状态暂未确认",
        ));
    }
    let Some(factory) = service.wsl_remote_library_factory.as_ref() else {
        return Err(error(
            StatusCode::NOT_IMPLEMENTED,
            "当前安装包未提供 WSL Rust 远端助手",
        ));
    };
    let permit = service
        .remote_slots
        .clone()
        .try_acquire_owned()
        .map_err(|_| error(StatusCode::SERVICE_UNAVAILABLE, "WSL 读取繁忙，请稍后重试"))?;
    let library = factory
        .open_wsl(&target.distribution, &target.user, &target.codex_home)
        .map_err(|_| error(StatusCode::SERVICE_UNAVAILABLE, "无法准备 WSL Rust 读取器"))?;
    let writer = service
        .wsl_remote_writer_factory
        .as_ref()
        .map(|factory| {
            factory.open_wsl_writer(&target.distribution, &target.user, &target.codex_home)
        })
        .transpose()
        .map_err(|_| error(StatusCode::SERVICE_UNAVAILABLE, "无法准备 WSL 会话控制器"))?;
    Ok(RemoteLibrary {
        host_id: target.id,
        read_scope: json!([target.distribution, target.user, target.codex_home]).to_string(),
        library,
        wsl: true,
        writer,
        _permit: permit,
    })
}

async fn inspect_remote_diagnostics(
    service: Shared,
    index: usize,
    host_id: String,
    alias: String,
    thread: Option<Uuid>,
) -> (usize, DiagnosticsHost) {
    let diagnostics = match open_remote_library(&service, &host_id, &alias) {
        Ok(remote) => match tokio::time::timeout(
            Duration::from_secs(35),
            remote.library.discovery_diagnostics(thread),
        )
        .await
        {
            Ok(Ok(report)) => report,
            _ => DiscoveryDiagnostics::unavailable(
                DiscoveryPhase::Ssh,
                DiscoveryReason::RemoteReadFailed,
            ),
        },
        Err(_) => DiscoveryDiagnostics::unavailable(
            DiscoveryPhase::Ssh,
            DiscoveryReason::RemoteReadFailed,
        ),
    };
    (
        index,
        DiagnosticsHost {
            host: format!("remote-{}", index + 1),
            diagnostics,
        },
    )
}

fn remote_entry(entry: &mut Value, host_id: &str, wsl: bool, can_interrupt: bool) {
    entry["host"] = json!(host_id);
    entry["access"]["canReadSubagents"] = json!(true);
    if let Some(cwd) = entry["cwd"].as_str() {
        entry["projectKey"] = json!(format!("{host_id}|{cwd}"));
    }
    entry["access"]["readOnly"] = json!(!can_interrupt);
    entry["access"]["canReconnect"] = json!(false);
    entry["access"]["canSend"] = json!(false);
    entry["access"]["canInterrupt"] = json!(can_interrupt);
    entry["access"]["canApprove"] = json!(false);
    if wsl {
        entry["runtime"] = json!("wsl");
        entry["access"]["source"] = json!("cli");
        entry["access"]["runtime"] = json!("wsl");
    }
}

fn resume_available(service: &Gateway, source: Source) -> bool {
    matches!(source, Source::Cli | Source::Ide)
        && LocalRuntime::supports_live_session(&service.profile.codex_home)
}

fn decorate_local_access(service: &Gateway, source: Source, access: &mut Value) {
    access["canReconnect"] = json!(resume_available(service, source));
    access["canReadSubagents"] = json!(codex_enabled(service));
    if crate::workspace::available(service, source) {
        access["workspaceScope"] = json!("project");
    }
}

fn local_attachments_available(service: &Gateway, source: Source) -> bool {
    cfg!(any(
        target_os = "linux",
        all(windows, target_arch = "x86_64")
    )) && crate::workspace::available(service, source)
}

async fn decorate_live(service: &Gateway, thread_id: Uuid, state: &mut Value, login: Option<&str>) {
    state["access"]["gateway"] = json!("rust");
    let source = match state["access"]["source"].as_str() {
        Some("cli") => Source::Cli,
        Some("ide") => Source::Ide,
        _ => Source::Desktop,
    };
    decorate_local_access(service, source, &mut state["access"]);
    let live = service.live_sessions.read().await.get(&thread_id).cloned();
    let Some(live) = live else {
        return;
    };
    match live.live_status().await {
        Ok(Some(bridge_codex::live::LiveThreadStatus { status, can_send })) => {
            let idle = status == "idle";
            let active_turn = if status == "active" {
                live.active_turn().await.ok().flatten()
            } else {
                None
            };
            let has_active_turn = active_turn.is_some();
            state["connected"] = json!(true);
            state["status"] = json!(status);
            state["activeTurnId"] = json!(active_turn);
            state["access"]["readOnly"] = json!(false);
            state["access"]["canSend"] = json!(can_send);
            state["access"]["canInterrupt"] = json!(active_turn.is_some());
            let mut requests = live.pending_approvals();
            let questions =
                visible_async_questions(service, &live, source, login, &mut state["access"]).await;
            let questions_verified = questions.is_some();
            requests.extend(questions.unwrap_or_default());
            state["access"]["canApprove"] = json!(!requests.is_empty());
            let can_compact = idle && questions_verified && requests.is_empty();
            state["requests"] = json!(requests);
            state["access"]["canReconnect"] = json!(true);
            state["access"]["canConfigure"] =
                json!(idle && matches!(source, Source::Cli | Source::Ide));
            state["access"]["canChangeModel"] = json!(idle);
            state["access"]["canSelectSkills"] = json!(can_send);
            let files = local_attachments_available(service, source);
            let can_archive = can_compact
                && live
                    .owner()
                    .await
                    .is_ok_and(|owner| owner.thread.thread_id == thread_id);
            state["capabilities"] = json!({
                "send":can_send,
                "sendModes":{"send":can_send,"queue":false,"steer":false},
                "projectReferences":can_send && files,
                "projectReferenceScope":if files {"project"} else {"unsupported"},
                "attachments":can_send && files,
                "skills":can_send,
                "models":idle,
                "stop":has_active_turn,
                "compact":can_compact,
                "archive":can_archive,
                "unarchive":can_archive
            });
            state["capabilities"]["terminal"] = json!(crate::workspace::available(service, source));
            if matches!(status.as_str(), "idle" | "systemError")
                && questions_verified
                && requests.is_empty()
                && matches!(source, Source::Cli | Source::Ide)
                && codex_enabled(service)
                && let Ok(Some(turn)) = live.continuation_target().await
                && service
                    .receipts
                    .can_continue_task(thread_id, &turn)
                    .unwrap_or(false)
            {
                state["capabilities"]["resumeTask"] = json!(true);
                state["access"]["canResumeTask"] = json!(true);
                state["resumeTurnId"] = json!(turn);
            }
            if codex_enabled(service)
                && matches!(source, Source::Cli | Source::Ide)
                && let Ok(modes) = live.work_modes().await
            {
                codex_modes::decorate(state, modes, can_send && can_compact);
            }
            if source == Source::Cli
                && service.local_management
                && codex_enabled(service)
                && let Some(login) = login
            {
                service
                    .codex_predictions
                    .decorate(login, &live, can_send && can_compact, state)
                    .await;
            }
            if can_send
                && can_archive
                && crate::workspace::available(service, source)
                && let Some(login) = login
                && let Some((_, account)) = service.codex_predictions.binding(login, &live)
                && (state["draftAccountIdentity"] == account
                    || source == Source::Ide
                        && live
                            .joined_account()
                            .await
                            .is_ok_and(|value| value == account))
            {
                state["access"]["canEditMessages"] = json!(true);
            }
        }
        Ok(None) if live.verify_archived().await.is_ok() => {
            state["archived"] = json!(true);
            state["access"]["canReconnect"] = json!(false);
            state["capabilities"]["unarchive"] = json!(true);
        }
        _ => service.remove_stale_session(&live).await,
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReconnectRequest {
    activate: bool,
}

async fn reconnect(
    State(service): State<Shared>,
    Path(id): Path<Uuid>,
    Query(options): Query<Options>,
    headers: HeaderMap,
    Json(input): Json<ReconnectRequest>,
) -> Response {
    if !options.local() {
        return error(StatusCode::BAD_REQUEST, "未知主机");
    }
    if !input.activate {
        return error(StatusCode::BAD_REQUEST, "必须由用户明确确认恢复会话");
    }
    connect_local_codex(service, id, headers).await
}

async fn connect_local_codex(service: Shared, id: Uuid, headers: HeaderMap) -> Response {
    if !resume_available(&service, Source::Cli) {
        return error(
            StatusCode::NOT_IMPLEMENTED,
            "当前平台或 Codex 原生运行时不支持经过身份核验的会话恢复",
        );
    }
    let _resume = service.resume_lock.lock().await;
    // Drop the registry read guard before probing the owner or acquiring a write guard.
    let existing = service.live_sessions.read().await.get(&id).cloned();
    if let Some(live) = existing {
        if matches!(live.status().await, Ok(Some(_))) {
            cli_connections::claim_codex(&service, &headers, &live);
            drop(_resume);
            codex_prediction::attach(&service, &headers, &live).await;
            return Json(json!({"status":"connected","threadId":id})).into_response();
        }
        if live.verify_archived().await.is_ok() {
            return error(StatusCode::CONFLICT, "请先在已归档列表中恢复会话");
        }
        service.remove_stale_session(&live).await;
    }
    let home = service.profile.codex_home.clone();
    let runtime = match tokio::task::spawn_blocking(move || LocalRuntime::discover(home)).await {
        Ok(Ok(runtime)) => runtime,
        _ => {
            return error(
                StatusCode::SERVICE_UNAVAILABLE,
                "找不到可用的本机 Codex 原生运行时",
            );
        }
    };
    let pending = match PendingCodexThread::prepare(
        runtime,
        &service.codex,
        id,
        Duration::from_secs(5),
        Duration::from_secs(10),
    )
    .await
    {
        Ok(pending) => pending,
        Err(_) => {
            return error(
                StatusCode::SERVICE_UNAVAILABLE,
                "无法安全核验 Codex 会话身份",
            );
        }
    };
    let receipts = service.receipts.clone();
    let can_resume = match tokio::task::spawn_blocking(move || receipts.reserve_resume(id)).await {
        Ok(Ok(allowed)) => allowed,
        _ => return error(StatusCode::SERVICE_UNAVAILABLE, "无法保存会话恢复回执"),
    };
    if !can_resume {
        return (
            StatusCode::CONFLICT,
            Json(json!({"code":"resume_result_unknown","error":"上次恢复结果尚未确认；请先检查 Codex 会话，不会自动重复恢复"})),
        )
            .into_response();
    }
    let live = match pending.resume(Duration::from_secs(15)).await {
        Ok(live) => live,
        Err(ResumeFailure::NotSent(_)) => {
            let receipts = service.receipts.clone();
            let _ = tokio::task::spawn_blocking(move || receipts.finish_resume(id, false)).await;
            return error(
                StatusCode::SERVICE_UNAVAILABLE,
                "Codex 未恢复会话；未提交任何消息",
            );
        }
        Err(ResumeFailure::Unknown(_)) => {
            return (
                StatusCode::CONFLICT,
                Json(json!({"code":"resume_result_unknown","error":"Codex 恢复结果尚未确认；不会自动重复恢复"})),
            )
                .into_response();
        }
    };
    let receipts = service.receipts.clone();
    if !matches!(
        tokio::task::spawn_blocking(move || receipts.finish_resume(id, true)).await,
        Ok(Ok(()))
    ) {
        live.close().await;
        return error(
            StatusCode::SERVICE_UNAVAILABLE,
            "会话恢复回执无法保存，已关闭临时连接",
        );
    }
    let live = Arc::new(live);
    let updates = service.updates.clone();
    let notification_service = Arc::downgrade(&service);
    live.start_notification_watch_with_events(
        move |thread_id| updates.invalidate_session(thread_id),
        move |thread_id, value| {
            if let Some(service) = notification_service.upgrade() {
                crate::notifications::on_codex_event(service, thread_id, value);
            }
        },
    )
    .await;
    cli_connections::claim_codex(&service, &headers, &live);
    service.live_sessions.write().await.insert(id, live.clone());
    drop(_resume);
    codex_prediction::attach(&service, &headers, &live).await;
    service.updates.invalidate_session(id);
    Json(json!({"status":"connected","threadId":id})).into_response()
}

async fn check_upload_target(
    service: &Gateway,
    thread_id: Uuid,
    options: &Options,
) -> Result<(), Response> {
    if !options.local() {
        return Err(error(StatusCode::BAD_REQUEST, "附件仅支持本机 Codex 会话"));
    }
    if !crate::workspace::local_access(service) {
        return Err(error(StatusCode::FORBIDDEN, "本机附件不可用"));
    }
    let live = service
        .live_sessions
        .read()
        .await
        .get(&thread_id)
        .cloned()
        .ok_or_else(|| error(StatusCode::CONFLICT, "请先明确恢复此 Codex 会话"))?;
    let owner = live
        .owner()
        .await
        .map_err(|_| error(StatusCode::CONFLICT, "Codex 原生会话身份已变化；请重新核验"))?;
    if !local_attachments_available(service, owner.thread.source) {
        return Err(error(
            StatusCode::BAD_REQUEST,
            "附件仅支持已核验的本机 Codex CLI/IDE 会话",
        ));
    }
    if !live
        .live_status()
        .await
        .ok()
        .flatten()
        .is_some_and(|state| state.can_send)
    {
        return Err(error(
            StatusCode::CONFLICT,
            "Codex 当前不接受直接输入，无法上传附件",
        ));
    }
    Ok(())
}

async fn upload(
    State(service): State<Shared>,
    Path(thread_id): Path<Uuid>,
    Query(options): Query<Options>,
    RawQuery(raw_query): RawQuery,
    body: Bytes,
) -> Response {
    if let Err(response) = check_upload_target(&service, thread_id, &options).await {
        return response;
    }
    let mut upload_ids = raw_query_values(&raw_query, "id").into_iter();
    let (Some(id), None) = (upload_ids.next(), upload_ids.next()) else {
        return error(StatusCode::BAD_REQUEST, "附件标识或文件名无效");
    };
    let Some(name) = options.name else {
        return error(StatusCode::BAD_REQUEST, "附件标识或文件名无效");
    };
    if body.is_empty() || body.len() > crate::uploads::MAX_FILE_BYTES {
        return error(StatusCode::BAD_REQUEST, "每个附件需为 1 字节至 20 MB");
    }
    let Ok(id) = Uuid::parse_str(&id) else {
        return error(StatusCode::BAD_REQUEST, "附件标识无效");
    };
    let store = service.uploads.clone();
    let result = tokio::task::spawn_blocking(move || store.put(thread_id, id, &name, &body)).await;
    match result {
        Ok(Ok(value)) => Json(value).into_response(),
        Ok(Err(message)) => error(StatusCode::BAD_REQUEST, &message),
        Err(_) => error(StatusCode::SERVICE_UNAVAILABLE, "附件上传失败"),
    }
}

fn attachment_preview_response(
    preview: crate::uploads::Preview,
    headers: &HeaderMap,
    download: bool,
) -> Response {
    let etag = format!("\"{}\"", preview.sha256);
    let etag_header = header::HeaderValue::from_str(&etag)
        .unwrap_or_else(|_| header::HeaderValue::from_static("\"invalid\""));
    if headers
        .get(header::IF_NONE_MATCH)
        .and_then(|value| value.to_str().ok())
        == Some(etag.as_str())
    {
        let mut response = StatusCode::NOT_MODIFIED.into_response();
        response.headers_mut().insert(header::ETAG, etag_header);
        response.headers_mut().insert(
            header::CACHE_CONTROL,
            header::HeaderValue::from_static("private, no-store"),
        );
        return response;
    }
    let mime = match preview.mime.as_str() {
        "image/png" => "image/png",
        "image/jpeg" => "image/jpeg",
        "image/gif" => "image/gif",
        "image/webp" => "image/webp",
        _ => "application/octet-stream",
    };
    let variant = header::HeaderValue::from_str(&preview.variant)
        .unwrap_or_else(|_| header::HeaderValue::from_static("original"));
    let mut response = preview.bytes.into_response();
    response
        .headers_mut()
        .insert(header::CONTENT_TYPE, header::HeaderValue::from_static(mime));
    response.headers_mut().insert(header::ETAG, etag_header);
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        header::HeaderValue::from_static("private, no-store"),
    );
    response.headers_mut().insert("x-preview-variant", variant);
    response.headers_mut().insert(
        header::CONTENT_DISPOSITION,
        header::HeaderValue::from_static(if download {
            "attachment; filename=image"
        } else {
            "inline"
        }),
    );
    response
}

async fn upload_preview(
    State(service): State<Shared>,
    Path((thread_id, upload_id)): Path<(Uuid, String)>,
    Query(options): Query<Options>,
    headers: HeaderMap,
) -> Response {
    if !options.local() || !crate::workspace::local_access(&service) {
        return error(StatusCode::BAD_REQUEST, "图片附件地址无效");
    }
    let Ok(upload_id) = Uuid::parse_str(&upload_id) else {
        return error(StatusCode::BAD_REQUEST, "图片附件标识无效");
    };
    if !matches!(options.download.as_deref(), None | Some("1")) {
        return error(StatusCode::BAD_REQUEST, "图片下载参数无效");
    }
    let download = options.download.is_some();
    let variant = if download || options.variant.as_deref() == Some("original") {
        "original"
    } else {
        "thumb"
    };
    let store = service.uploads.clone();
    match tokio::task::spawn_blocking(move || store.preview(thread_id, upload_id, variant)).await {
        Ok(Ok(preview)) => attachment_preview_response(preview, &headers, download),
        _ => error(StatusCode::NOT_FOUND, "图片附件已不可用，请重新上传"),
    }
}

async fn upload_thumbnail(
    State(service): State<Shared>,
    Path((thread_id, upload_id)): Path<(Uuid, String)>,
    Query(options): Query<Options>,
    body: Bytes,
) -> Response {
    if let Err(response) = check_upload_target(&service, thread_id, &options).await {
        return response;
    }
    if body.is_empty() || body.len() > crate::uploads::MAX_THUMB_BYTES {
        return error(StatusCode::BAD_REQUEST, "缩略图需为 1 字节至 1 MB");
    }
    let Ok(upload_id) = Uuid::parse_str(&upload_id) else {
        return error(StatusCode::BAD_REQUEST, "缩略图标识无效");
    };
    let (Some(width), Some(height)) = (options.width, options.height) else {
        return error(StatusCode::BAD_REQUEST, "缩略图尺寸无效");
    };
    let store = service.uploads.clone();
    match tokio::task::spawn_blocking(move || {
        store.set_thumbnail(thread_id, upload_id, &body, width, height)
    })
    .await
    {
        Ok(Ok(value)) => Json(value).into_response(),
        Ok(Err(message)) => error(StatusCode::BAD_REQUEST, &message),
        Err(_) => error(StatusCode::SERVICE_UNAVAILABLE, "缩略图上传失败"),
    }
}

async fn upload_image_preview(
    State(service): State<Shared>,
    Path((thread_id, desktop_id)): Path<(Uuid, String)>,
    Query(options): Query<Options>,
    headers: HeaderMap,
) -> Response {
    if !options.local() || !crate::workspace::local_access(&service) {
        return error(StatusCode::BAD_REQUEST, "图片附件地址无效");
    }
    let store = service.uploads.clone();
    match tokio::task::spawn_blocking(move || store.preview_by_desktop_id(thread_id, &desktop_id))
        .await
    {
        Ok(Ok(preview)) => attachment_preview_response(preview, &headers, false),
        _ => error(StatusCode::NOT_FOUND, "图片引用已失效"),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ContinueTaskRequest {
    id: Uuid,
    turn_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SendRequest {
    id: Uuid,
    text: String,
    mode: Option<String>,
    work_mode: Option<String>,
    skills: Option<Vec<String>>,
    attachments: Option<Vec<String>>,
    references: Option<Vec<bridge_providers::workspace::ReferenceInput>>,
    ui_locale: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RenameRequest {
    id: Uuid,
    title: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CompactRequest {
    id: Uuid,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ArchiveRequest {
    id: Uuid,
    archived: bool,
    #[serde(default)]
    disconnect: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct OrganizationRequest {
    id: Uuid,
    kind: String,
    target_id: Option<String>,
    expected_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct DeleteRequest {
    id: Uuid,
    scope: Vec<Uuid>,
    confirmed: bool,
    #[serde(default)]
    retry: Option<Vec<Uuid>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct StopRequest {
    expected_turn_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RespondRequest {
    request_id: Value,
    response: ApprovalResponseInput,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ModelSettingsRequest {
    model: String,
    effort: Option<String>,
    fast_mode: Option<bool>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ApprovalDecision {
    decision: String,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum ApprovalResponseInput {
    Decision(ApprovalDecision),
    Answers(ApprovalAnswers),
    AsyncQuestionSkip(AsyncQuestionSkip),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ApprovalAnswers {
    answers: BTreeMap<String, Vec<String>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct AsyncQuestionSkip {
    action: String,
    question_id: String,
}

fn valid_organization_id(value: Option<&str>) -> bool {
    value.is_none_or(|value| {
        !value.is_empty() && value.chars().count() <= 200 && !value.chars().any(char::is_control)
    })
}

fn stop_receipt_id(thread_id: Uuid, turn_id: &str) -> Uuid {
    Uuid::new_v5(
        &thread_id,
        format!("codex/turn-interrupt/{turn_id}").as_bytes(),
    )
}

async fn compact(
    State(service): State<Shared>,
    Path(id): Path<Uuid>,
    Query(options): Query<Options>,
    Json(input): Json<CompactRequest>,
) -> Response {
    if !options.local() {
        return error(StatusCode::BAD_REQUEST, "未知主机");
    }
    if input.id.is_nil() {
        return error(StatusCode::BAD_REQUEST, "压缩请求标识无效");
    }
    let Some(live) = service.live_sessions.read().await.get(&id).cloned() else {
        return error(StatusCode::CONFLICT, "请先明确恢复此 Codex 会话");
    };
    let owner = match live.owner().await {
        Ok(owner) if owner.thread.thread_id == id => owner,
        Ok(_) => return error(StatusCode::CONFLICT, "Codex 会话归属已变化；请重新核验"),
        Err(_) => return error(StatusCode::CONFLICT, "Codex 原生会话身份已变化；请重新核验"),
    };
    match submit(
        live.as_ref(),
        service.receipts.as_ref(),
        &owner,
        input.id,
        Operation::Compact,
    )
    .await
    {
        Ok(Delivery::Accepted) => {
            service.updates.invalidate_session(id);
            Json(json!({"status":"accepted","id":input.id})).into_response()
        }
        Ok(Delivery::Unknown) => (
            StatusCode::CONFLICT,
            Json(json!({
                "status":"unknown",
                "code":"compact_result_unknown",
                "error":"压缩结果尚未确认；请检查原会话，不会自动重试"
            })),
        )
            .into_response(),
        Ok(Delivery::Rejected) => (
            StatusCode::CONFLICT,
            Json(json!({"error":"Codex 未接收上下文压缩；未提交压缩请求"})),
        )
            .into_response(),
        Err(_) => error(
            StatusCode::SERVICE_UNAVAILABLE,
            "上下文压缩结果未确认；请检查 Codex 状态",
        ),
    }
}

async fn archive(
    State(service): State<Shared>,
    Path(id): Path<Uuid>,
    Query(options): Query<Options>,
    Json(input): Json<ArchiveRequest>,
) -> Response {
    if !options.local() {
        return error(StatusCode::BAD_REQUEST, "未知主机");
    }
    if input.id.is_nil() || input.disconnect && !input.archived {
        return error(StatusCode::BAD_REQUEST, "聊天归档设置无效");
    }
    let Some(live) = service.live_sessions.read().await.get(&id).cloned() else {
        return error(
            StatusCode::CONFLICT,
            "请先明确恢复此 Codex 会话；归档不会隐式启动原生执行者",
        );
    };
    let owner = match live.owner().await {
        Ok(owner) if owner.thread.thread_id == id => owner,
        Ok(_) => return error(StatusCode::CONFLICT, "Codex 会话归属已变化；请重新核验"),
        Err(_) => return error(StatusCode::CONFLICT, "Codex 原生会话身份已变化；请重新核验"),
    };
    match submit(
        live.as_ref(),
        service.receipts.as_ref(),
        &owner,
        input.id,
        Operation::Archive {
            archived: input.archived,
            disconnect: input.disconnect,
        },
    )
    .await
    {
        Ok(Delivery::Accepted) => {
            service.updates.invalidate_session(id);
            Json(json!({"status":"confirmed","id":input.id,"archived":input.archived}))
                .into_response()
        }
        Ok(Delivery::Unknown) => (
            StatusCode::CONFLICT,
            Json(json!({
                "status":"unknown",
                "code":"archive_result_unknown",
                "error":"归档结果待核对，请检查原聊天；不会自动重试"
            })),
        )
            .into_response(),
        Ok(Delivery::Rejected) => (
            StatusCode::CONFLICT,
            Json(json!({"error":"Codex 未接收归档设置；未修改聊天"})),
        )
            .into_response(),
        Err(_) => error(
            StatusCode::SERVICE_UNAVAILABLE,
            "归档结果未确认；请检查 Codex 状态",
        ),
    }
}

async fn organization_read(
    State(service): State<Shared>,
    Path(id): Path<Uuid>,
    Query(options): Query<Options>,
) -> Response {
    if !options.local() {
        return error(StatusCode::BAD_REQUEST, "未知主机");
    }
    let Some(live) = service.live_sessions.read().await.get(&id).cloned() else {
        return error(
            StatusCode::CONFLICT,
            "请先明确恢复此 Codex 会话；不会隐式启动原生执行者",
        );
    };
    match live.organization_snapshot().await {
        Ok(snapshot) => Json(snapshot).into_response(),
        Err(_) => error(
            StatusCode::SERVICE_UNAVAILABLE,
            "原生侧边栏暂不可用，请稍后重试",
        ),
    }
}

async fn organization_write(
    State(service): State<Shared>,
    Path(thread_id): Path<Uuid>,
    Query(options): Query<Options>,
    Json(input): Json<OrganizationRequest>,
) -> Response {
    if !options.local() {
        return error(StatusCode::BAD_REQUEST, "未知主机");
    }
    if input.id.is_nil()
        || !matches!(input.kind.as_str(), "project" | "section")
        || !valid_organization_id(input.target_id.as_deref())
        || !valid_organization_id(input.expected_id.as_deref())
    {
        return error(StatusCode::BAD_REQUEST, "会话分类设置无效");
    }
    let Some(live) = service.live_sessions.read().await.get(&thread_id).cloned() else {
        return error(
            StatusCode::CONFLICT,
            "请先明确恢复此 Codex 会话；不会隐式启动原生执行者",
        );
    };
    let owner = match live.owner().await {
        Ok(owner) if owner.thread.thread_id == thread_id => owner,
        Ok(_) => return error(StatusCode::CONFLICT, "Codex 会话归属已变化；请重新核验"),
        Err(_) => return error(StatusCode::CONFLICT, "Codex 原生会话身份已变化；请重新核验"),
    };
    if let Ok(Some(status)) = live.status().await
        && status != "idle"
    {
        return error(StatusCode::CONFLICT, "Codex 任务仍在运行；请先停止后再删除");
    }
    match submit(
        live.as_ref(),
        service.receipts.as_ref(),
        &owner,
        input.id,
        Operation::Organization {
            category: input.kind.clone(),
            target_id: input.target_id.clone(),
            expected_id: input.expected_id.clone(),
        },
    )
    .await
    {
        Ok(Delivery::Accepted) => match live.organization_snapshot().await {
            Ok(mut snapshot) => {
                snapshot["status"] = json!("confirmed");
                snapshot["requestId"] = json!(input.id);
                service.updates.invalidate_session(thread_id);
                Json(snapshot).into_response()
            }
            Err(_) => (
                StatusCode::CONFLICT,
                Json(json!({
                    "status":"unknown",
                    "code":"organization_result_unknown",
                    "error":"分类结果待核对，请刷新会话列表"
                })),
            )
                .into_response(),
        },
        Ok(Delivery::Unknown) => (
            StatusCode::CONFLICT,
            Json(json!({
                "status":"unknown",
                "code":"organization_result_unknown",
                "error":"分类结果待核对，请检查原聊天；不会自动重试"
            })),
        )
            .into_response(),
        Ok(Delivery::Rejected) => (
            StatusCode::CONFLICT,
            Json(json!({"error":"Codex 未接收分类设置；未修改聊天"})),
        )
            .into_response(),
        Err(_) => error(
            StatusCode::SERVICE_UNAVAILABLE,
            "分类结果未确认；请检查 Codex 状态",
        ),
    }
}

async fn delete_preview(
    State(service): State<Shared>,
    Path(id): Path<Uuid>,
    Query(options): Query<Options>,
) -> Response {
    if !options.local() {
        return error(StatusCode::BAD_REQUEST, "未知主机");
    }
    let Some(live) = service.live_sessions.read().await.get(&id).cloned() else {
        return error(
            StatusCode::CONFLICT,
            "请先明确恢复此 Codex 会话；不会隐式启动原生执行者",
        );
    };
    let owner = match live.owner().await {
        Ok(owner) if owner.thread.thread_id == id => owner,
        _ => return error(StatusCode::CONFLICT, "Codex 原生会话身份已变化；请重新核验"),
    };
    let retry = match service.receipts.unknown_deletions(&owner) {
        Ok(ids) => ids,
        Err(_) => return error(StatusCode::SERVICE_UNAVAILABLE, "删除回执暂不可用"),
    };
    let title = service
        .library
        .history(id, 1)
        .await
        .ok()
        .filter(|history| history.session.id == id)
        .map(|history| history.session.title)
        .filter(|title| !title.is_empty())
        .unwrap_or_else(|| id.to_string());
    let mut result = json!({
        "id":id,
        "sessions":[{"id":id,"title":title,"archived":false}],
        "scope":[id],
        "subagentCount":0
    });
    if !retry.is_empty() {
        result["retry"] = json!(retry);
    }
    Json(result).into_response()
}

async fn delete_write(
    State(service): State<Shared>,
    Path(thread_id): Path<Uuid>,
    Query(options): Query<Options>,
    Json(input): Json<DeleteRequest>,
) -> Response {
    if !options.local() {
        return error(StatusCode::BAD_REQUEST, "未知主机");
    }
    let _delete_lock = service.lock_delete(thread_id).await;
    if input.id.is_nil()
        || !input.confirmed
        || input.scope != vec![thread_id]
        || input.scope.iter().any(Uuid::is_nil)
        || input.retry.as_ref().is_some_and(|retry| {
            retry.is_empty() || retry.iter().any(Uuid::is_nil) || retry.len() > 16
        })
    {
        return error(StatusCode::BAD_REQUEST, "请重新确认删除范围");
    }
    let Some(live) = service.live_sessions.read().await.get(&thread_id).cloned() else {
        return error(
            StatusCode::CONFLICT,
            "请先明确恢复此 Codex 会话；不会隐式启动原生执行者",
        );
    };
    let owner = match live.owner().await {
        Ok(owner) if owner.thread.thread_id == thread_id => owner,
        Ok(_) => return error(StatusCode::CONFLICT, "Codex 会话归属已变化；请重新核验"),
        Err(_) => return error(StatusCode::CONFLICT, "Codex 原生会话身份已变化；请重新核验"),
    };
    let pending_retries = match service.receipts.unknown_deletions(&owner) {
        Ok(ids) => ids,
        Err(_) => return error(StatusCode::SERVICE_UNAVAILABLE, "删除回执暂不可用"),
    };
    let mut requested_retries = input.retry.clone().unwrap_or_default();
    requested_retries.sort_unstable();
    let mut expected_retries = pending_retries.clone();
    expected_retries.sort_unstable();
    if requested_retries != expected_retries || requested_retries.contains(&input.id) {
        return error(
            StatusCode::CONFLICT,
            "此前删除结果仍待核对；请重新打开菜单并确认仍存在的会话",
        );
    }
    match submit(
        live.as_ref(),
        service.receipts.as_ref(),
        &owner,
        input.id,
        Operation::Delete {
            scope: input.scope.clone(),
        },
    )
    .await
    {
        Ok(Delivery::Accepted) => {
            if !pending_retries.is_empty()
                && service
                    .receipts
                    .confirm_deletion_retries(&owner, &pending_retries)
                    .is_err()
            {
                return error(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "会话已删除，但旧删除回执尚未完成核对",
                );
            }
            let mut sessions = service.live_sessions.write().await;
            if sessions
                .get(&thread_id)
                .is_some_and(|current| Arc::ptr_eq(current, &live))
            {
                sessions.remove(&thread_id);
            }
            drop(sessions);
            live.close().await;
            service.updates.invalidate_session(thread_id);
            Json(json!({
                "status":"confirmed",
                "id":thread_id,
                "scope":input.scope
            }))
            .into_response()
        }
        Ok(Delivery::Unknown) => (
            StatusCode::CONFLICT,
            Json(json!({
                "status":"unknown",
                "code":"delete_result_unknown",
                "error":"删除结果待核对；不会自动重试，请先在原客户端检查"
            })),
        )
            .into_response(),
        Ok(Delivery::Rejected) => (
            StatusCode::CONFLICT,
            Json(json!({"error":"Codex 未接收删除请求；未删除聊天"})),
        )
            .into_response(),
        Err(_) => error(
            StatusCode::SERVICE_UNAVAILABLE,
            "删除结果未确认；请检查 Codex 状态",
        ),
    }
}

async fn stop(
    State(service): State<Shared>,
    Path(id): Path<Uuid>,
    Query(options): Query<Options>,
    Json(input): Json<StopRequest>,
) -> Response {
    if !valid_codex_turn_id(&input.expected_turn_id) {
        return error(StatusCode::BAD_REQUEST, "Codex 任务标识无效");
    }
    if !options.local() {
        let remote = match remote_library(&service, &options).await {
            Ok(Some(remote)) if remote.wsl => remote,
            Ok(Some(_)) => {
                return error(
                    StatusCode::NOT_IMPLEMENTED,
                    "SSH Codex 会话目前只支持只读访问；未发送停止请求",
                );
            }
            Ok(None) => return error(StatusCode::BAD_REQUEST, "未知主机"),
            Err(response) => return response,
        };
        let Some(writer) = remote.writer else {
            return error(
                StatusCode::NOT_IMPLEMENTED,
                "此 WSL 目标没有已核验的 Rust 会话控制器；未发送停止请求",
            );
        };
        let turn_id = input.expected_turn_id;
        let submission_id = stop_receipt_id(id, &turn_id);
        return match tokio::time::timeout(
            Duration::from_secs(35),
            writer.stop(id, turn_id, submission_id),
        )
        .await
        {
            Ok(Ok(Delivery::Accepted)) => Json(json!({"status":"accepted"})).into_response(),
            Ok(Ok(Delivery::Unknown)) => Json(json!({"status":"unknown"})).into_response(),
            Ok(Ok(Delivery::Rejected)) => (
                StatusCode::CONFLICT,
                Json(json!({"error":"WSL Codex 当前任务已变化；未停止其他任务"})),
            )
                .into_response(),
            _ => error(
                StatusCode::SERVICE_UNAVAILABLE,
                "WSL 停止结果未确认；请检查目标内 Codex 状态，不会自动重发",
            ),
        };
    }
    let Some(live) = service.live_sessions.read().await.get(&id).cloned() else {
        return error(StatusCode::CONFLICT, "请先明确恢复此 Codex 会话");
    };
    let owner = match live.owner().await {
        Ok(owner) => owner,
        Err(_) => return error(StatusCode::CONFLICT, "Codex 原生会话身份已变化；请重新核验"),
    };
    let turn_id = input.expected_turn_id;
    let submission_id = stop_receipt_id(id, &turn_id);
    match submit(
        live.as_ref(),
        service.receipts.as_ref(),
        &owner,
        submission_id,
        Operation::Stop { turn: turn_id },
    )
    .await
    {
        Ok(Delivery::Accepted) => Json(json!({"status":"accepted"})).into_response(),
        Ok(Delivery::Unknown) => Json(json!({"status":"unknown"})).into_response(),
        Ok(Delivery::Rejected) => (
            StatusCode::CONFLICT,
            Json(json!({"error":"Codex 当前任务已变化；未停止其他任务"})),
        )
            .into_response(),
        Err(_) => error(
            StatusCode::SERVICE_UNAVAILABLE,
            "停止结果未确认；请检查 Codex 状态",
        ),
    }
}

async fn respond(
    State(service): State<Shared>,
    Path(id): Path<Uuid>,
    Query(options): Query<Options>,
    headers: HeaderMap,
    Json(input): Json<RespondRequest>,
) -> Response {
    if !options.local() {
        return error(StatusCode::BAD_REQUEST, "未知主机");
    }
    if let Some(request_id) = input.request_id.as_str()
        && request_id.starts_with("async:")
    {
        let Some(login) = service.auth.session_owner(&headers) else {
            return error(StatusCode::UNAUTHORIZED, "请登录");
        };
        return respond_async_question(service, id, &login, request_id.to_owned(), input.response)
            .await;
    }
    let response = match input.response {
        ApprovalResponseInput::Decision(decision) => {
            if !matches!(decision.decision.as_str(), "accept" | "decline" | "cancel") {
                return error(StatusCode::BAD_REQUEST, "审批操作无效");
            }
            CodexApprovalResponse::Decision(decision.decision)
        }
        ApprovalResponseInput::Answers(answers) => CodexApprovalResponse::Answers(answers.answers),
        ApprovalResponseInput::AsyncQuestionSkip(_) => {
            return error(StatusCode::BAD_REQUEST, "跳过操作只适用于异步问题");
        }
    };
    let Some(live) = service.live_sessions.read().await.get(&id).cloned() else {
        return error(StatusCode::CONFLICT, "请先明确恢复此 Codex 会话");
    };
    match live.respond_to_approval(&input.request_id, response).await {
        Ok(()) => {
            service.updates.invalidate_session(id);
            Json(json!({"submitted":true})).into_response()
        }
        Err(
            ApprovalResponseError::InvalidRequestId
            | ApprovalResponseError::InvalidDecision
            | ApprovalResponseError::InvalidResponse,
        ) => error(StatusCode::BAD_REQUEST, "审批请求标识或操作无效"),
        Err(ApprovalResponseError::UnsupportedDecision) => {
            error(StatusCode::BAD_REQUEST, "该审批不支持所选操作")
        }
        Err(ApprovalResponseError::NotPending) => {
            error(StatusCode::CONFLICT, "此审批已处理、已过期或不属于当前会话")
        }
        Err(ApprovalResponseError::Unavailable | ApprovalResponseError::UnknownResult) => {
            service.updates.invalidate_session(id);
            error(
                StatusCode::CONFLICT,
                "审批结果未确认；请检查 Codex 状态，不会自动重试",
            )
        }
    }
}

fn question_binding(
    service: &Gateway,
    login: &str,
    live: &Arc<bridge_codex::LiveCodexThread>,
) -> Option<(Uuid, String)> {
    if !crate::workspace::local_access(service)
        || service.shutdown.is_cancelled()
        || !service.auth.active_owner(login)
        || !service
            .live_sessions
            .try_read()
            .ok()?
            .get(&live.thread_id())
            .is_some_and(|current| Arc::ptr_eq(current, live))
    {
        return None;
    }
    service.codex_predictions.binding(login, live)
}

// A shared connection does not give a second login permission to act on a
// question. An unverified snapshot must not be treated as an empty queue.
async fn visible_async_questions(
    service: &Gateway,
    live: &Arc<bridge_codex::LiveCodexThread>,
    source: Source,
    login: Option<&str>,
    access: &mut Value,
) -> Option<Vec<Value>> {
    if !crate::workspace::available(service, source) {
        return Some(Vec::new());
    }
    let requests = live.pending_async_questions().await.ok()?;
    if requests.is_empty() {
        return Some(requests);
    }
    let owner = live.owner().await.ok()?;
    if owner.thread.source != source {
        return None;
    }
    let mut visible = Vec::new();
    for request in requests {
        let id = request["id"].as_str()?;
        let skipped = service.receipts.async_question_skips(&owner, id).ok()?;
        if let Some(request) = visible_async_question_request(request, &skipped) {
            visible.push(request);
        }
    }
    if visible.is_empty() {
        return Some(visible);
    }
    let login = login?;
    if let Some(binding) = question_binding(service, login, live)
        && live
            .joined_account()
            .await
            .is_ok_and(|account| account == binding.1)
        && question_binding(service, login, live).as_ref() == Some(&binding)
    {
        return Some(visible);
    }
    // Another login may already be connected, hiding the normal reconnect prompt.
    access["questionJoinRequired"] = json!(true);
    None
}

async fn respond_async_question(
    service: Shared,
    id: Uuid,
    login: &str,
    request_id: String,
    response: ApprovalResponseInput,
) -> Response {
    if !crate::workspace::local_access(&service) {
        return error(StatusCode::FORBIDDEN, "本机 Codex 控制未启用");
    }
    if request_id.len() > 1_024 || request_id.chars().any(char::is_control) {
        return error(StatusCode::BAD_REQUEST, "异步问题请求标识无效");
    }
    let Some(live) = service.live_sessions.read().await.get(&id).cloned() else {
        return error(StatusCode::CONFLICT, "请先明确恢复此 Codex 会话");
    };
    let Some(binding) = question_binding(&service, login, &live) else {
        return error(StatusCode::CONFLICT, "请用当前登录明确恢复此 Codex 会话");
    };
    let access = JoinedQuestion {
        live: &live,
        account: &binding.1,
        authorized: &|| question_binding(&service, login, &live).as_ref() == Some(&binding),
    };
    let _request_lock = service.lock_async_question(id).await;
    let owner = match access.owner().await {
        Ok(owner)
            if owner.thread.thread_id == id
                && matches!(owner.thread.source, Source::Cli | Source::Ide) =>
        {
            owner
        }
        Ok(_) => return error(StatusCode::BAD_REQUEST, "异步问题只支持本机 Codex CLI/IDE"),
        Err(_) => return error(StatusCode::CONFLICT, "Codex 原生会话身份已变化；请重新核验"),
    };
    let request = match live.pending_async_questions().await {
        Ok(requests) => requests
            .into_iter()
            .find(|request| request["id"].as_str() == Some(&request_id)),
        Err(_) => {
            return error(
                StatusCode::SERVICE_UNAVAILABLE,
                "Codex 异步问题状态暂不可用",
            );
        }
    };
    let Some(request) = request else {
        return error(StatusCode::CONFLICT, "此请求已处理或已过期");
    };
    let skipped = match service.receipts.async_question_skips(&owner, &request_id) {
        Ok(skipped) => skipped,
        Err(_) => return error(StatusCode::SERVICE_UNAVAILABLE, "异步问题跳过状态暂不可用"),
    };
    let Some(request) = visible_async_question_request(request, &skipped) else {
        return error(StatusCode::CONFLICT, "此请求已处理或已过期");
    };
    let Some(visible) = request["params"]["questions"].as_array() else {
        return error(StatusCode::CONFLICT, "异步问题内容已变化");
    };
    match response {
        ApprovalResponseInput::AsyncQuestionSkip(skip) => {
            if skip.action != "skip" {
                return error(StatusCode::BAD_REQUEST, "跳过操作无效");
            }
            if !visible
                .iter()
                .any(|question| question["id"].as_str() == Some(&skip.question_id))
            {
                return error(StatusCode::CONFLICT, "此问题已处理或已过期");
            }
            if !access.owner().await.is_ok_and(|current| current == owner) {
                return error(StatusCode::CONFLICT, "异步问题连接已变化");
            }
            if service
                .receipts
                .skip_async_question(&owner, &request_id, &skip.question_id)
                .is_err()
            {
                return error(StatusCode::SERVICE_UNAVAILABLE, "无法保存异步问题跳过状态");
            }
            service.updates.invalidate_session(id);
            Json(json!({"status":"skipped","questionId":skip.question_id})).into_response()
        }
        ApprovalResponseInput::Answers(answers) => {
            let (submission, operation) =
                match prepare_async_question_answer(id, &request, answers.answers) {
                    Ok(prepared) => prepared,
                    Err(reason) => return error(StatusCode::BAD_REQUEST, &reason.to_string()),
                };
            match submit(
                &access,
                service.receipts.as_ref(),
                &owner,
                submission,
                operation,
            )
            .await
            {
                Ok(Delivery::Accepted) => {
                    service.updates.invalidate_session(id);
                    Json(json!({"status":"accepted"})).into_response()
                }
                Ok(Delivery::Unknown) => {
                    service.updates.invalidate_session(id);
                    Json(json!({"status":"unknown"})).into_response()
                }
                Ok(Delivery::Rejected) => error(
                    StatusCode::CONFLICT,
                    "Codex 未接收异步问题答案；请刷新状态后重试",
                ),
                Err(_) => error(StatusCode::CONFLICT, "异步问题已变化或提交结果未确认"),
            }
        }
        ApprovalResponseInput::Decision(_) => {
            error(StatusCode::BAD_REQUEST, "异步问题回应格式无效")
        }
    }
}

async fn continue_task(
    State(service): State<Shared>,
    Path(thread): Path<Uuid>,
    Query(options): Query<Options>,
    Json(input): Json<ContinueTaskRequest>,
) -> Response {
    if !options.local()
        || thread.is_nil()
        || input.id.is_nil()
        || !valid_codex_turn_id(&input.turn_id)
    {
        return error(StatusCode::BAD_REQUEST, "继续任务请求无效");
    }
    if !codex_enabled(&service) {
        return error(StatusCode::FORBIDDEN, "当前 Codex 入口未启用");
    }
    let Some(live) = service.live_sessions.read().await.get(&thread).cloned() else {
        return error(StatusCode::CONFLICT, "请先明确恢复此 Codex 会话");
    };
    let Ok(owner) = live.owner().await else {
        return error(StatusCode::CONFLICT, "Codex 会话归属已变化");
    };
    if owner.thread.thread_id != thread {
        return error(StatusCode::CONFLICT, "Codex 会话归属不匹配");
    }
    let result = submit(
        live.as_ref(),
        service.receipts.as_ref(),
        &owner,
        input.id,
        Operation::ContinueTask {
            turn: input.turn_id,
        },
    )
    .await;
    service.updates.invalidate_session(thread);
    match result {
        Ok(Delivery::Rejected) | Err(_) => error(
            StatusCode::CONFLICT,
            "原生任务已变化或正在等待确认，请刷新后再继续",
        ),
        Ok(status) => Json(json!({"status":status})).into_response(),
    }
}

async fn send(
    State(service): State<Shared>,
    Path(id): Path<Uuid>,
    Query(options): Query<Options>,
    Json(input): Json<SendRequest>,
) -> Response {
    if !options.local() {
        return error(StatusCode::BAD_REQUEST, "未知主机");
    }
    let references = input.references.unwrap_or_default();
    let attachment_ids = input.attachments.unwrap_or_default();
    let mut seen_attachment_ids = std::collections::HashSet::with_capacity(attachment_ids.len());
    let invalid_attachment_ids = attachment_ids.iter().any(|value| {
        Uuid::parse_str(value)
            .ok()
            .filter(|id| !id.is_nil())
            .is_none_or(|id| !seen_attachment_ids.insert(id))
    });
    if input.id.is_nil()
        || input.text.chars().count() > 100_000
        || input.text.trim().is_empty() && references.is_empty() && attachment_ids.is_empty()
    {
        return error(StatusCode::BAD_REQUEST, "消息内容或提交标识无效");
    }
    let work_mode = match input.work_mode.as_deref() {
        None => None,
        Some("default") => Some(bridge_domain::codex_modes::CollaborationMode::Default),
        Some("plan") if codex_enabled(&service) => {
            Some(bridge_domain::codex_modes::CollaborationMode::Plan)
        }
        Some("goal")
            if input.mode.as_deref().is_none_or(|mode| mode == "send")
                && references.is_empty()
                && attachment_ids.is_empty()
                && input.skills.as_ref().is_none_or(Vec::is_empty)
                && input
                    .ui_locale
                    .as_ref()
                    .is_none_or(|locale| locale.len() <= 32)
                && bridge_domain::codex_modes::valid_objective(&input.text) =>
        {
            return codex_modes::create(service, id, input.id, input.text).await;
        }
        _ => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({"code":"send_not_submitted",
            "error":"工作模式或目标内容无效，目标仅支持 1 至 4000 字的纯文本"})),
            )
                .into_response();
        }
    };
    if input.mode.as_deref().is_some_and(|mode| mode != "send")
        || input.skills.as_ref().is_some_and(|skills| skills.len() > 8)
        || attachment_ids.len() > 10
        || invalid_attachment_ids
        || references.len().saturating_add(attachment_ids.len()) > 10
        || input
            .ui_locale
            .as_ref()
            .is_some_and(|locale| locale.len() > 32)
    {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"code":"send_not_submitted","error":"当前仅支持普通文本、项目内引用、附件和已验证 Skill；未提交消息"})),
        )
            .into_response();
    }
    let Some(live) = service.live_sessions.read().await.get(&id).cloned() else {
        return error(StatusCode::CONFLICT, "请先明确恢复此 Codex 会话");
    };
    let owner = match live.owner().await {
        Ok(owner) => owner,
        Err(_) => return error(StatusCode::CONFLICT, "Codex 原生会话身份已变化；请重新核验"),
    };
    if (!references.is_empty() || !attachment_ids.is_empty())
        && !local_attachments_available(&service, owner.thread.source)
    {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"code":"send_not_submitted","error":"附件和项目引用仅支持已核验的本机 Codex CLI/IDE 会话；未提交消息"})),
        ).into_response();
    }
    let uploads = service.uploads.clone();
    let cwd = PathBuf::from(owner.thread.cwd.as_str());
    let files = tokio::task::spawn_blocking(move || {
        let references = if references.is_empty() {
            Vec::new()
        } else {
            bridge_providers::workspace::resolve_references(&cwd, references)?
        };
        let attachments = uploads.resolve(id, &attachment_ids)?;
        Ok::<_, String>((references, attachments))
    })
    .await;
    let (references, attachments) = match files {
        Ok(Ok(files)) => files,
        Ok(Err(message)) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({"code":"send_not_submitted","error":message})),
            )
                .into_response();
        }
        Err(_) => {
            return error(
                StatusCode::SERVICE_UNAVAILABLE,
                "附件状态暂不可用；未提交消息",
            );
        }
    };
    match submit(
        live.as_ref(),
        service.receipts.as_ref(),
        &owner,
        input.id,
        Operation::Send {
            text: input.text,
            work_mode,
            skills: input.skills.unwrap_or_default(),
            references,
            attachments,
        },
    )
    .await
    {
        Ok(Delivery::Accepted) => Json(json!({"status":"accepted"})).into_response(),
        Ok(Delivery::Unknown) => Json(json!({"status":"unknown"})).into_response(),
        Ok(Delivery::Rejected) => (
            StatusCode::BAD_REQUEST,
            Json(json!({"code":"send_not_submitted","error":"Codex 未接收消息；未自动重发"})),
        )
            .into_response(),
        Err(_) => error(
            StatusCode::SERVICE_UNAVAILABLE,
            "Codex 会话不可用；请检查状态后再继续",
        ),
    }
}

async fn rename(
    State(service): State<Shared>,
    Path(id): Path<Uuid>,
    Query(options): Query<Options>,
    Json(input): Json<RenameRequest>,
) -> Response {
    if !options.local() {
        return error(StatusCode::BAD_REQUEST, "未知主机");
    }
    let title = input.title.trim();
    if input.id.is_nil()
        || title.is_empty()
        || title.chars().count() > 120
        || title.chars().any(char::is_control)
    {
        return error(StatusCode::BAD_REQUEST, "聊天标题或请求标识无效");
    }
    let Some(live) = service.live_sessions.read().await.get(&id).cloned() else {
        return error(
            StatusCode::CONFLICT,
            "请先明确恢复此 Codex 会话；标题未修改",
        );
    };
    let owner = match live.owner().await {
        Ok(owner) => owner,
        Err(_) => return error(StatusCode::CONFLICT, "Codex 原生会话身份已变化；标题未修改"),
    };
    if !matches!(owner.thread.source, Source::Cli | Source::Ide) {
        return error(StatusCode::BAD_REQUEST, "当前会话来源不支持重命名");
    }
    match submit(
        live.as_ref(),
        service.receipts.as_ref(),
        &owner,
        input.id,
        Operation::Rename {
            title: title.to_owned(),
        },
    )
    .await
    {
        Ok(Delivery::Accepted) => {
            service.updates.invalidate_session(id);
            Json(json!({"status":"accepted","title":title})).into_response()
        }
        Ok(Delivery::Unknown) => (
            StatusCode::CONFLICT,
            Json(json!({"status":"unknown","code":"rename_result_unknown",
                "error":"标题结果尚未确认；不会自动重试"})),
        )
            .into_response(),
        Ok(Delivery::Rejected) => error(StatusCode::BAD_REQUEST, "Codex 未接收标题；标题未修改"),
        Err(_) => error(
            StatusCode::SERVICE_UNAVAILABLE,
            "Codex 会话不可用；标题未修改",
        ),
    }
}

async fn list(State(service): State<Shared>, Query(options): Query<Options>) -> Response {
    let is_local = options.local();
    let prefix = options.scope.as_deref() == Some("host");
    let recent = options.order.as_deref() == Some("recent");
    let source = match options.source.as_deref() {
        Some("cli") => Some(Source::Cli),
        Some("wsl") => Some(Source::Cli),
        Some("desktop") => Some(Source::Desktop),
        Some("ide") => Some(Source::Ide),
        None | Some("all") => None,
        _ => return error(StatusCode::BAD_REQUEST, "未知会话来源"),
    };
    let remote = match remote_library(&service, &options).await {
        Ok(remote) => remote,
        Err(response) => return response,
    };
    let pins = match pins::codex_ids(&service, remote.as_ref()).await {
        Ok(pins) => pins,
        Err(response) => return response,
    };
    let search = Search {
        source,
        query: options.q,
        offset: options.offset,
        archived: options.archived,
    };
    if let Some(remote) = remote {
        let none = HashSet::new();
        let priority = if recent { &pins } else { &none };
        let result = tokio::time::timeout(
            Duration::from_secs(35),
            pins::remote_page(&remote, search, prefix, priority),
        )
        .await;
        return match result {
            Ok(Ok(page)) => {
                let sessions = page
                    .sessions
                    .iter()
                    .map(|session| {
                        let mut entry = timeline::entry(session);
                        entry["bridgePinned"] = json!(pins.contains(&session.id));
                        remote_entry(
                            &mut entry,
                            &remote.host_id,
                            remote.wsl,
                            remote.wsl && remote.writer.is_some(),
                        );
                        entry
                    })
                    .collect::<Vec<_>>();
                Json(json!({"sessions":sessions,"availableSources":page.available_sources,
                    "remoteHosts":[],"unavailableHosts":[],"complete":true,"hasMore":page.has_more}))
                    .into_response()
            }
            _ => error(StatusCode::SERVICE_UNAVAILABLE, "SSH 远端会话列表不可用"),
        };
    }
    if !is_local {
        return error(StatusCode::BAD_REQUEST, "未知主机");
    }
    let checkpoint = service.mobile_events.checkpoint();
    let remote_hosts = service.codex.remote_hosts().await;
    let priority = if recent {
        pins.iter().copied().collect()
    } else {
        Vec::new()
    };
    match service.codex.sidebar(search, prefix, priority).await {
        Ok(page) => {
            let (remote_hosts, unavailable_hosts, complete) = match remote_hosts {
                Ok(hosts) => (
                    hosts
                        .into_iter()
                        .map(|host| host.host_id)
                        .collect::<Vec<_>>(),
                    Vec::<Value>::new(),
                    true,
                ),
                Err(_) => (
                    Vec::new(),
                    vec![
                        json!({"host":"local","label":"此电脑","error":"无法读取 SSH 主机登记，请检查 Codex 全局状态"}),
                    ],
                    false,
                ),
            };
            let live_sessions = service.live_sessions.read().await;
            let mut value = json!({"sessions":page.sessions.iter().map(|session| {
                let mut entry = timeline::entry(session);
                entry["bridgePinned"] = json!(pins.contains(&session.id));
                decorate_local_access(&service, session.source, &mut entry["access"]);
                if options.archived {
                    entry["archived"] = json!(true);
                    entry["access"]["canReconnect"] = json!(false);
                    entry["capabilities"]["unarchive"] = json!(live_sessions.get(&session.id)
                        .is_some_and(|live| live.matches_listing(session)));
                }
                entry
            }).collect::<Vec<_>>(),
                "availableSources":page.available_sources,"remoteHosts":remote_hosts,"unavailableHosts":unavailable_hosts,"complete":complete,"hasMore":page.has_more});
            if let Ok(checkpoint) = checkpoint {
                value["notificationRead"] = checkpoint;
            }
            Json(value).into_response()
        }
        Err(_) => error(
            StatusCode::SERVICE_UNAVAILABLE,
            "无法读取 Codex 会话索引，请检查原生数据目录",
        ),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SubagentQuery {
    host: Option<String>,
    entry: Option<String>,
    id: Option<Uuid>,
}

async fn subagents(
    State(service): State<Shared>,
    Path(thread): Path<Uuid>,
    Query(query): Query<SubagentQuery>,
    headers: HeaderMap,
) -> Response {
    if thread.is_nil() || query.id.is_some_and(|id| id.is_nil() || id == thread) {
        return error(StatusCode::BAD_REQUEST, "子智能体标识无效");
    }
    let Some(login) = service.auth.session_owner(&headers) else {
        return error(StatusCode::UNAUTHORIZED, "请登录");
    };
    let options = Options {
        host: query.host,
        entry: query.entry,
        ..Options::default()
    };
    let wsl = options
        .host
        .as_deref()
        .is_some_and(|host| host.starts_with("wsl:"));
    if !wsl && !codex_enabled(&service) {
        return error(StatusCode::SERVICE_UNAVAILABLE, "Codex 入口未启用");
    }
    let remote = match remote_library(&service, &options).await {
        Ok(remote) => remote,
        Err(response) => return response,
    };
    let library: &dyn bridge_app::Library = match &remote {
        Some(remote) => remote.library.as_ref(),
        None if options.local() => service.library.as_ref(),
        None => return error(StatusCode::BAD_REQUEST, "未知主机"),
    };
    let read =
        tokio::time::timeout(Duration::from_secs(35), library.subagents(thread, query.id)).await;
    if let Some(remote) = remote {
        let current = if remote.wsl {
            service
                .wsl_targets
                .get(&remote.host_id)
                .ok()
                .flatten()
                .filter(|target| target.enabled)
                .map(|target| {
                    json!([target.distribution, target.user, target.codex_home]).to_string()
                })
        } else {
            service.codex.remote_hosts().await.ok().and_then(|hosts| {
                hosts
                    .into_iter()
                    .find(|host| host.host_id == remote.host_id)
                    .map(|host| host.alias)
            })
        };
        if current.as_deref() != Some(remote.read_scope.as_str()) {
            return error(StatusCode::CONFLICT, "子智能体所属主机已变化");
        }
    }
    if !wsl && !codex_enabled(&service) {
        return error(StatusCode::SERVICE_UNAVAILABLE, "Codex 入口未启用");
    }
    if !service.auth.active_owner(&login) {
        return error(StatusCode::UNAUTHORIZED, "请登录");
    }
    match read {
        Ok(Ok(view)) if view.matches(thread, query.id) => Json(view).into_response(),
        _ => error(StatusCode::NOT_FOUND, "子智能体记录不可用"),
    }
}

async fn history(
    State(service): State<Shared>,
    Path(id): Path<Uuid>,
    Query(options): Query<Options>,
    headers: HeaderMap,
) -> Response {
    let remote = match remote_library(&service, &options).await {
        Ok(remote) => remote,
        Err(response) => return response,
    };
    if let Some(remote) = remote {
        let result =
            tokio::time::timeout(Duration::from_secs(35), remote.library.history(id, 100)).await;
        return match result {
            Ok(Ok(history)) if history.session.id == id => {
                let mut view = timeline::view(&history);
                remote_entry(
                    &mut view,
                    &remote.host_id,
                    remote.wsl,
                    remote.wsl && remote.writer.is_some(),
                );
                Json(view).into_response()
            }
            _ => error(StatusCode::NOT_FOUND, "SSH 远端会话历史不可用"),
        };
    }
    if !options.local() {
        return error(StatusCode::BAD_REQUEST, "未知主机");
    }
    let checkpoint = service.mobile_events.chat_checkpoint(id);
    match service.library.history(id, 100).await {
        Ok(history) => {
            let mut view = timeline::view(&history);
            annotate_image_attachments(&service.uploads, id, &mut view);
            decorate_live(
                &service,
                id,
                &mut view,
                service.auth.session_owner(&headers).as_deref(),
            )
            .await;
            if let Some(checkpoint) = checkpoint {
                view["notificationRead"] = checkpoint;
            }
            Json(view).into_response()
        }
        Err(_) => error(StatusCode::NOT_FOUND, "会话历史不可用"),
    }
}

async fn read(
    State(service): State<Shared>,
    Path((id, action)): Path<(Uuid, String)>,
    Query(options): Query<Options>,
    RawQuery(raw_query): RawQuery,
    headers: HeaderMap,
) -> Response {
    if action == "catalog" && !matches!(options.kind.as_deref(), Some("models" | "skills")) {
        return error(StatusCode::BAD_REQUEST, "不支持的 Codex 目录类型");
    }
    if action == "catalog" && options.kind.as_deref() == Some("skills") && !options.local() {
        return error(
            StatusCode::BAD_REQUEST,
            "Skill 目录目前只支持本机 Codex 会话",
        );
    }
    let remote = match remote_library(&service, &options).await {
        Ok(remote) => remote,
        Err(response) => return response,
    };
    if let Some(remote) = remote {
        return read_remote(service, remote, id, action, options, headers).await;
    }
    if !options.local() {
        return error(StatusCode::BAD_REQUEST, "未知主机");
    }
    if action == "message-management" {
        return message_management(service, id, options, raw_query, headers).await;
    }
    if action == "notifications" {
        return crate::notifications::session(
            State(service),
            Path(id),
            Query(crate::notifications::SessionNotificationQuery { host: options.host }),
            Method::GET,
            None,
        )
        .await;
    }
    if action == "observe" {
        return observe(service, id, options).await;
    }
    if action == "catalog" {
        if options.kind.as_deref() == Some("skills") {
            let limit = options.limit.unwrap_or(200).clamp(1, 500) as u16;
            return match service
                .skill_catalog_reader
                .skills(
                    id,
                    options.q,
                    options.offset,
                    limit,
                    skill_ids(&raw_query),
                    options.refresh,
                )
                .await
            {
                Ok(catalog) => Json(catalog).into_response(),
                Err(_) => error(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "当前 Codex 原生 Skill 目录不可用；不会启动或切换 Codex 运行时",
                ),
            };
        }
        return match service.catalog_reader.models(id).await {
            Ok(catalog) => Json(catalog).into_response(),
            Err(_) => error(
                StatusCode::SERVICE_UNAVAILABLE,
                "当前 Codex 原生模型目录不可用；不会切换模型提供方",
            ),
        };
    }
    if !matches!(
        action.as_str(),
        "timeline" | "conversation" | "changes" | "poll" | "events" | "detail"
    ) {
        return error(StatusCode::NOT_FOUND, "该能力尚未提供");
    }
    if action == "events" {
        return events(service, headers, id);
    }
    if action == "poll" && options.after.is_some_and(|after| after >= 0) {
        tokio::time::sleep(Duration::from_secs(4)).await;
    }
    if service.auth.session(&headers).is_none() {
        return error(StatusCode::UNAUTHORIZED, "请登录");
    }
    if action == "detail" {
        let (Some(key), Some(version)) = (options.key, options.version) else {
            return error(StatusCode::BAD_REQUEST, "缺少历史消息定位参数");
        };
        return match service
            .library
            .history_detail(id, key.clone(), version, options.offset as usize)
            .await
        {
            Ok(detail) => {
                let mut data = json!(detail);
                codex_images::detail(&service, id, &key, &detail, &mut data);
                Json(data).into_response()
            }
            Err(_) => error(StatusCode::CONFLICT, "消息内容已变化，请重新打开"),
        };
    }
    if action == "poll" {
        let Ok(history) = service.library.history(id, 100).await else {
            return error(StatusCode::NOT_FOUND, "会话历史不可用");
        };
        let mut state = timeline::view(&history);
        annotate_image_attachments(&service.uploads, id, &mut state);
        decorate_live(
            &service,
            id,
            &mut state,
            service.auth.session_owner(&headers).as_deref(),
        )
        .await;
        return Json(json!({"state":state})).into_response();
    }
    // Newer notifications can arrive while history is being read. Only the
    // cursor from before this read is eligible for a visible-chat ack.
    let checkpoint = service.mobile_events.chat_checkpoint(id);
    let Ok(history_page) = service
        .library
        .history_page(
            id,
            options.before.clone(),
            options.limit.unwrap_or(20).clamp(1, 100) as u16,
        )
        .await
    else {
        return error(StatusCode::NOT_FOUND, "会话历史不可用");
    };
    let mut page = timeline::history_page(&history_page);
    if let Some(rows) = page["rows"].as_array_mut() {
        for (row, data) in history_page.rows.iter().zip(rows) {
            codex_images::project(&service, id, row, data);
        }
    }
    if let Some(meta) = page.get_mut("meta") {
        decorate_live(
            &service,
            id,
            meta,
            service.auth.session_owner(&headers).as_deref(),
        )
        .await;
        if let Some(checkpoint) = checkpoint {
            meta["notificationRead"] = checkpoint;
        }
    }
    if action == "changes" {
        if !page["reset"].as_bool().unwrap_or(false)
            && options.epoch.as_deref() == page["epoch"].as_str()
            && options.after == Some(0)
        {
            page["rows"] = json!([]);
        } else {
            page["reset"] = json!(true);
        }
    }
    Json(page).into_response()
}

async fn draft_account_identity(service: &Gateway) -> String {
    let identity =
        match tokio::time::timeout(Duration::from_secs(5), service.codex.identity_snapshot()).await
        {
            Ok(Ok(identity)) => identity,
            _ => return String::new(),
        };
    readonly_accounts_snapshot(&identity)
        .ok()
        .and_then(|snapshot| snapshot["activeId"].as_str().map(str::to_owned))
        .unwrap_or_default()
}

async fn message_management(
    service: Shared,
    id: Uuid,
    options: Options,
    raw_query: Option<String>,
    headers: HeaderMap,
) -> Response {
    if !options.local() {
        return error(StatusCode::BAD_REQUEST, "未知主机");
    }
    let Some(login) = service.auth.session_owner(&headers) else {
        return error(StatusCode::UNAUTHORIZED, "请登录");
    };
    let requested = raw_query_values(&raw_query, "id");
    if requested.len() > 16 {
        return error(StatusCode::BAD_REQUEST, "最多查询 16 条消息");
    }
    let mut receipt_ids = Vec::with_capacity(requested.len());
    for value in requested {
        let Ok(receipt) = Uuid::parse_str(&value) else {
            return error(StatusCode::BAD_REQUEST, "消息标识无效");
        };
        if receipt.is_nil() || receipt_ids.contains(&receipt) {
            return error(StatusCode::BAD_REQUEST, "消息标识无效");
        }
        receipt_ids.push(receipt);
    }

    let live = service.live_sessions.read().await.get(&id).cloned();
    let owner = match live.as_ref() {
        Some(live) => live.owner().await.ok(),
        None => None,
    };
    let identity = if owner.is_some() {
        draft_account_identity(&service).await
    } else {
        String::new()
    };
    let mut receipts = Vec::with_capacity(receipt_ids.len());
    if let Some(owner) = owner.as_ref() {
        for receipt_id in receipt_ids {
            let status = match service.receipts.status(owner, receipt_id) {
                Ok(Some(Delivery::Accepted)) => "accepted",
                Ok(Some(Delivery::Rejected)) => "rejected",
                Ok(Some(Delivery::Unknown)) => "unknown",
                Ok(None) => "notFound",
                Err(_) => return error(StatusCode::SERVICE_UNAVAILABLE, "消息回执暂不可用"),
            };
            receipts.push(json!({"id":receipt_id,"status":status}));
        }
    } else {
        receipts.extend(
            receipt_ids
                .into_iter()
                .map(|receipt_id| json!({"id":receipt_id,"status":"notFound"})),
        );
    }

    let scope = json!([
        id,
        identity,
        owner.as_ref().map(|value| &value.thread.provider)
    ]);
    let version = hex::encode(Sha256::digest(
        serde_json::to_vec(&scope).unwrap_or_default(),
    ));
    let mut result = json!({
        "version":version,
        "queue":[],
        "unknown":[],
        "receipts":receipts,
        "draftAccountIdentity":identity,
        "identityPending":false,
        "capabilities":{"reorder":false,"withdraw":false,"edit":false,
            "modeSwitch":false,"composerEdit":false}
    });

    if let (Some(live), Some(owner)) = (live, owner) {
        if owner.thread.source == Source::Desktop {
            // The existing panel distinguishes an unavailable native queue
            // (null) from an empty one ([]) and an unsupported source (absent).
            result["nativeQueue"] = Value::Null;
            if !identity.is_empty() {
                let native = live
                    .native_queue(|| {
                        service
                            .auth
                            .session_owner(&headers)
                            .filter(|id| id == &login)
                    })
                    .await;
                if draft_account_identity(&service).await != identity {
                    return error(StatusCode::CONFLICT, "账号已变化，请刷新消息管理");
                }
                if let Ok(rows) = native {
                    result["nativeQueue"] = json!(rows);
                }
            }
        }
        if !service
            .live_sessions
            .read()
            .await
            .get(&id)
            .is_some_and(|current| Arc::ptr_eq(current, &live))
        {
            return error(StatusCode::CONFLICT, "会话连接已变化，请刷新消息管理");
        }
    }
    if service.auth.session_owner(&headers).as_deref() != Some(login.as_str()) {
        return error(StatusCode::UNAUTHORIZED, "请登录");
    }
    Json(result).into_response()
}

fn annotate_image_attachments(
    store: &crate::uploads::UploadStore,
    thread_id: Uuid,
    value: &mut Value,
) {
    if let Some(state) = value.get_mut("state") {
        annotate_image_attachments(store, thread_id, state);
    }
    if let Some(turns) = value.get_mut("turns").and_then(Value::as_array_mut) {
        for message in turns
            .iter_mut()
            .filter_map(|turn| turn.get_mut("messages").and_then(Value::as_array_mut))
            .flatten()
        {
            annotate_message_images(store, thread_id, message);
        }
    }
    if let Some(rows) = value.get_mut("rows").and_then(Value::as_array_mut) {
        for row in rows {
            annotate_message_images(store, thread_id, row);
        }
    }
}

fn annotate_message_images(
    store: &crate::uploads::UploadStore,
    thread_id: Uuid,
    message: &mut Value,
) {
    let Some(attachments) = message.get_mut("attachments").and_then(Value::as_array_mut) else {
        return;
    };
    let mut safe = Vec::with_capacity(attachments.len());
    for attachment in attachments.drain(..) {
        if attachment.get("type").and_then(Value::as_str) == Some("localImage") {
            if let Some(path) = attachment.get("path").and_then(Value::as_str)
                && let Some(image) = store.image_for_path(thread_id, path)
            {
                safe.push(image);
            }
        } else {
            safe.push(attachment);
        }
    }
    *attachments = safe;
}

fn raw_query_values(raw_query: &Option<String>, name: &str) -> Vec<String> {
    raw_query
        .as_deref()
        .into_iter()
        .flat_map(|query| query.split('&'))
        .filter_map(|pair| {
            let (key, value) = pair.split_once('=')?;
            (key == name).then(|| value.to_owned())
        })
        .collect()
}

fn skill_ids(raw_query: &Option<String>) -> Vec<String> {
    raw_query_values(raw_query, "id")
}

async fn read_remote(
    service: Shared,
    remote: RemoteLibrary,
    id: Uuid,
    action: String,
    options: Options,
    headers: HeaderMap,
) -> Response {
    if action == "notifications" {
        return Json(json!({"available":false,"watching":false})).into_response();
    }
    if action == "catalog" {
        let result = tokio::time::timeout(Duration::from_secs(35), remote.library.models(id)).await;
        return match result {
            Ok(Ok(catalog)) if catalog.kind == "models" => {
                Json(serde_json::to_value(catalog).unwrap_or(Value::Null)).into_response()
            }
            _ => error(
                StatusCode::SERVICE_UNAVAILABLE,
                "SSH 远端 Codex 原生模型目录不可用；不会切换模型提供方",
            ),
        };
    }
    if action == "events" {
        return remote_events(service, headers, id, remote);
    }
    if action == "observe" {
        return match tokio::time::timeout(Duration::from_secs(35), remote.library.observe(id)).await
        {
            Ok(Ok(observation)) if !observation.loaded || observation.thread_id == Some(id) => {
                let mut value = serde_json::to_value(observation).unwrap_or(Value::Null);
                if let Some(object) = value.as_object_mut() {
                    object.insert("host".into(), json!(remote.host_id));
                    if remote.wsl {
                        object.insert("runtime".into(), json!("wsl"));
                    }
                    object.insert(
                        "access".into(),
                        if remote.wsl {
                            json!({"gateway":"rust","readOnly":remote.writer.is_none(),"source":"cli","runtime":"wsl",
                                "canReconnect":false,"canSend":false,"canInterrupt":remote.writer.is_some(),"canApprove":false})
                        } else {
                            json!({"gateway":"rust","readOnly":true,"canReconnect":false,"canSend":false,
                                "canInterrupt":false,"canApprove":false})
                        },
                    );
                }
                Json(value).into_response()
            }
            Ok(Ok(_)) => error(StatusCode::CONFLICT, "SSH 远端返回了其他会话的状态"),
            _ => error(
                StatusCode::SERVICE_UNAVAILABLE,
                "SSH 远端 Codex 原生会话状态不可用；不会切换到本机会话",
            ),
        };
    }
    if !matches!(
        action.as_str(),
        "timeline" | "conversation" | "changes" | "poll" | "detail"
    ) {
        return error(StatusCode::NOT_FOUND, "该远端读取能力尚未提供");
    }
    if action == "detail" {
        let (Some(key), Some(version)) = (options.key, options.version) else {
            return error(StatusCode::BAD_REQUEST, "缺少历史消息定位参数");
        };
        let offset = options.offset as usize;
        let result = tokio::time::timeout(
            Duration::from_secs(35),
            remote
                .library
                .history_detail(id, key, version.clone(), offset),
        )
        .await;
        return match result {
            Ok(Ok(detail)) if detail.version == version && detail.offset == offset => {
                Json(serde_json::to_value(detail).unwrap_or(Value::Null)).into_response()
            }
            _ => error(StatusCode::CONFLICT, "远端消息内容已变化，请重新打开"),
        };
    }
    if action == "poll" && options.after.is_some_and(|after| after >= 0) {
        tokio::time::sleep(Duration::from_secs(4)).await;
    }
    if action == "poll" {
        let result =
            tokio::time::timeout(Duration::from_secs(35), remote.library.history(id, 100)).await;
        return match result {
            Ok(Ok(history)) if history.session.id == id => {
                let mut state = timeline::view(&history);
                remote_entry(
                    &mut state,
                    &remote.host_id,
                    remote.wsl,
                    remote.wsl && remote.writer.is_some(),
                );
                Json(json!({"state":state})).into_response()
            }
            _ => error(StatusCode::NOT_FOUND, "SSH 远端会话历史不可用"),
        };
    }
    let result = tokio::time::timeout(
        Duration::from_secs(35),
        remote.library.history_page(
            id,
            options.before,
            options.limit.unwrap_or(20).clamp(1, 100) as u16,
        ),
    )
    .await;
    let Ok(Ok(history_page)) = result else {
        return error(StatusCode::NOT_FOUND, "SSH 远端会话历史不可用");
    };
    if history_page.session.id != id {
        return error(StatusCode::CONFLICT, "SSH 远端返回了其他会话的历史");
    }
    let mut page = timeline::history_page(&history_page);
    if let Some(meta) = page.get_mut("meta") {
        remote_entry(
            meta,
            &remote.host_id,
            remote.wsl,
            remote.wsl && remote.writer.is_some(),
        );
    }
    if action == "changes" {
        if !page["reset"].as_bool().unwrap_or(false)
            && options.epoch.as_deref() == page["epoch"].as_str()
            && options.after == Some(0)
        {
            page["rows"] = json!([]);
        } else {
            page["reset"] = json!(true);
        }
    }
    Json(page).into_response()
}

async fn observe(service: Shared, id: Uuid, options: Options) -> Response {
    if !options.local() {
        return error(StatusCode::BAD_REQUEST, "未知主机");
    }
    match tokio::time::timeout(Duration::from_secs(12), service.codex.observe(id)).await {
        Ok(Ok(observation)) => Json(observation).into_response(),
        _ => error(
            StatusCode::SERVICE_UNAVAILABLE,
            "无法读取已运行的 Codex 原生会话；未启动或恢复会话",
        ),
    }
}

fn events(service: Shared, headers: HeaderMap, id: Uuid) -> Response {
    use axum::response::sse::{Event, KeepAlive, Sse};
    let (send, receive) = tokio::sync::mpsc::channel::<Result<Event, std::convert::Infallible>>(1);
    tokio::spawn(
        service
            .shutdown
            .clone()
            .run_until_cancelled_owned(async move {
                let mut previous = Vec::new();
                let mut sequence = 0u64;
                let mut invalidations = service.updates.subscribe_session_invalidations();
                let mut timeline_updates = service
                    .live_sessions
                    .read()
                    .await
                    .get(&id)
                    .cloned()
                    .map(|live| live.subscribe_timeline());
                loop {
                    if service.auth.session(&headers).is_none() {
                        let _ = send
                            .send(Ok(Event::default().event("logout").data("{}")))
                            .await;
                        break;
                    }
                    let Ok(history) = service.library.history(id, 100).await else {
                        break;
                    };
                    let mut state = timeline::view(&history);
                    decorate_live(
                        &service,
                        id,
                        &mut state,
                        service.auth.session_owner(&headers).as_deref(),
                    )
                    .await;
                    let payload = state.to_string();
                    let fingerprint = Sha256::digest(payload.as_bytes());
                    if previous != fingerprint[..] {
                        previous = fingerprint.to_vec();
                        sequence += 1;
                        let event = Event::default()
                            .event("state")
                            .id(sequence.to_string())
                            .data(payload);
                        if send.send(Ok(event)).await.is_err() {
                            break;
                        }
                    }
                    if timeline_updates.is_none() {
                        timeline_updates = service
                            .live_sessions
                            .read()
                            .await
                            .get(&id)
                            .cloned()
                            .map(|live| live.subscribe_timeline());
                    }
                    let invalidation = async {
                        loop {
                            match invalidations.recv().await {
                                Ok(crate::updates::Invalidation::Session(thread_id))
                                    if thread_id == id =>
                                {
                                    break true;
                                }
                                Ok(_) => continue,
                                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                                    break true;
                                }
                                Err(tokio::sync::broadcast::error::RecvError::Closed) => {
                                    break false;
                                }
                            }
                        }
                    };
                    let timeline_wakeup = async {
                        match timeline_updates.as_mut() {
                            Some(receiver) => match receiver.recv().await {
                                Ok(_)
                                | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => true,
                                Err(tokio::sync::broadcast::error::RecvError::Closed) => false,
                            },
                            None => {
                                tokio::time::sleep(Duration::from_secs(4)).await;
                                false
                            }
                        }
                    };
                    tokio::select! {
                        _ = send.closed() => break,
                        refresh = invalidation => if !refresh { break },
                        wake = timeline_wakeup => if !wake { timeline_updates = None },
                        _ = tokio::time::sleep(Duration::from_secs(4)) => {}
                    }
                }
            }),
    );
    Sse::new(tokio_stream::wrappers::ReceiverStream::new(receive))
        .keep_alive(KeepAlive::default())
        .into_response()
}

fn remote_events(service: Shared, headers: HeaderMap, id: Uuid, remote: RemoteLibrary) -> Response {
    use axum::response::sse::{Event, KeepAlive, Sse};
    let (send, receive) = tokio::sync::mpsc::channel::<Result<Event, std::convert::Infallible>>(1);
    let host_id = remote.host_id.clone();
    tokio::spawn(
        service
            .shutdown
            .clone()
            .run_until_cancelled_owned(async move {
                let mut previous = Vec::new();
                let mut sequence = 0u64;
                let mut next_remote = Some(remote);
                loop {
                    if send.is_closed() {
                        break;
                    }
                    if service.auth.session(&headers).is_none() {
                        let _ = send
                            .send(Ok(Event::default().event("logout").data("{}")))
                            .await;
                        break;
                    }
                    let current = match next_remote.take() {
                        Some(remote) => remote,
                        None => match if host_id.starts_with("wsl:") {
                            registered_wsl_library(&service, &host_id).await
                        } else {
                            registered_remote_library(&service, &host_id).await
                        } {
                            Ok(remote) => remote,
                            Err(_) => break,
                        },
                    };
                    let host_id = current.host_id.clone();
                    let wsl = current.wsl;
                    let can_interrupt = current.wsl && current.writer.is_some();
                    let history = tokio::time::timeout(
                        Duration::from_secs(35),
                        current.library.history(id, 100),
                    )
                    .await;
                    drop(current);
                    let Ok(Ok(history)) = history else {
                        break;
                    };
                    if history.session.id != id {
                        break;
                    }
                    let mut state = timeline::view(&history);
                    remote_entry(&mut state, &host_id, wsl, can_interrupt);
                    let payload = state.to_string();
                    let fingerprint = Sha256::digest(payload.as_bytes());
                    if previous != fingerprint[..] {
                        previous = fingerprint.to_vec();
                        sequence += 1;
                        let event = Event::default()
                            .event("state")
                            .id(sequence.to_string())
                            .data(payload);
                        if send.send(Ok(event)).await.is_err() {
                            break;
                        }
                    }
                    tokio::select! {
                        _ = send.closed() => break,
                        _ = tokio::time::sleep(Duration::from_secs(4)) => {}
                    }
                }
            }),
    );
    Sse::new(tokio_stream::wrappers::ReceiverStream::new(receive))
        .keep_alive(KeepAlive::default())
        .into_response()
}

async fn write(
    State(service): State<Shared>,
    Path((id, action)): Path<(Uuid, String)>,
    Query(options): Query<Options>,
    headers: HeaderMap,
) -> Response {
    if action == "history" {
        return history(State(service), Path(id), Query(options), headers).await;
    }
    if action == "send" {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"code":"send_not_submitted","error":"未连接原生执行者，消息未提交"})),
        )
            .into_response();
    }
    error(StatusCode::NOT_IMPLEMENTED, "此接入尚未提供原生控制")
}

async fn update_model_settings(
    State(service): State<Shared>,
    Path(id): Path<Uuid>,
    Query(options): Query<Options>,
    Json(input): Json<ModelSettingsRequest>,
) -> Response {
    if !options.local() {
        return error(StatusCode::BAD_REQUEST, "未知主机");
    }
    let Some(live) = service.live_sessions.read().await.get(&id).cloned() else {
        return (
            StatusCode::CONFLICT,
            Json(json!({"code":"session_not_resumed","error":"请先明确恢复此 Codex 会话；设置未发送"})),
        )
            .into_response();
    };
    let owner = match live.owner().await {
        Ok(owner) => owner,
        Err(_) => {
            return error(
                StatusCode::CONFLICT,
                "Codex 原生会话身份已变化；设置未发送，请重新核验会话",
            );
        }
    };
    match live
        .update_model_settings(&owner, input.model, input.effort, input.fast_mode)
        .await
    {
        Ok(outcome) => {
            service.updates.invalidate_session(id);
            let mut response = json!({"applied":true,"confirmed":outcome.confirmed,"model":outcome.model,
                "effort":outcome.effort});
            if let Some(service_tier) = outcome.service_tier {
                response["serviceTier"] = json!(service_tier);
            }
            Json(response).into_response()
        }
        Err(ModelSettingsFailure::Invalid(message)) => error(StatusCode::BAD_REQUEST, &message),
        Err(ModelSettingsFailure::Conflict(message)) => error(StatusCode::CONFLICT, &message),
        Err(ModelSettingsFailure::Unavailable(message)) => {
            error(StatusCode::SERVICE_UNAVAILABLE, &message)
        }
        Err(ModelSettingsFailure::Unknown(message)) => (
            StatusCode::CONFLICT,
            Json(json!({"code":"settings_result_unknown","error":message})),
        )
            .into_response(),
    }
}

#[cfg(test)]
mod tests {
    mod activity;
    mod antigravity_control;
    mod claude_workbench;
    mod cli_connections;
    mod cloud_web;
    mod codex_fork;
    mod codex_prediction;
    mod deepseek_control;
    mod display_browser;
    mod history_sync;
    mod mobile_subscriptions;
    #[cfg(any(windows, target_os = "linux"))]
    #[path = "../../../../test-support/antigravity.rs"]
    mod native_fixture;
    mod organization;
    mod pins;
    #[cfg(target_os = "linux")]
    mod remote_terminal;
    mod reset_outlook;
    mod system_notifications;
    #[cfg(target_os = "linux")]
    mod terminal;
    mod transfer_browser;

    use super::*;
    use crate::{
        auth::{Auth, AuthDevicesCommand},
        creation::{CreationFactory, CreationSession, SelectedRuntime},
        server::Gateway,
        updates::Updates,
    };
    use axum::{
        body::{Body, to_bytes},
        http::Request,
    };
    use bridge_app::DiscoveryDiagnosticsReader;
    use bridge_codex::app_server_stdio::StdioRequestError;
    use bridge_domain::{
        DiscoveryCounts, DiscoveryHomeSource, DiscoverySchema, FastMode, History, HistoryDetail,
        HistoryPage, HistoryRole, HistoryRow, Message, Model, ModelCatalog, ModelSource, Page,
        Search, Session, SessionObservation, Skill, SkillCatalog, SkillCatalogCache, Source, Turn,
    };
    use bridge_storage::{Directory, Journal, Profile, TransferUsageStore};
    use std::{
        collections::HashSet,
        path::{Path, PathBuf},
        sync::{
            Arc, Mutex as StdMutex,
            atomic::{AtomicBool, AtomicUsize, Ordering},
        },
    };
    use tokio::sync::{Mutex, RwLock};
    use tokio_stream::StreamExt;
    use tokio_util::sync::CancellationToken;
    use tower::ServiceExt;

    struct FakeState {
        methods: Vec<(String, Value)>,
        thread_id: Uuid,
        cwd: Option<String>,
        project_id: Option<String>,
        title: Option<String>,
        projects: Vec<Value>,
        project_pages: Vec<Value>,
        trusted: bool,
        config_layers: Vec<Value>,
        supports_projects: bool,
        supports_creation_models: bool,
        fail_once: Option<String>,
        launches: usize,
        closes: usize,
        opens: usize,
        launch_delay_ms: u64,
        replace_directory_after_launch: Option<PathBuf>,
    }

    #[derive(Clone)]
    struct FakeFactory {
        state: Arc<StdMutex<FakeState>>,
        executable: PathBuf,
    }

    struct FakeSession {
        state: Arc<StdMutex<FakeState>>,
    }

    #[async_trait::async_trait]
    impl CreationFactory for FakeFactory {
        fn supports_models(&self, _home: &std::path::Path) -> bool {
            self.state.lock().unwrap().supports_creation_models
        }

        async fn connect_owner(
            &self,
            runtime: &SelectedRuntime,
            _cli: bool,
        ) -> Result<Box<dyn CreationSession>, StdioRequestError> {
            self.launch(runtime, &runtime.home).await
        }

        async fn select(&self, codex_home: PathBuf) -> Result<SelectedRuntime, String> {
            Ok(SelectedRuntime {
                home: codex_home,
                executable: self.executable.clone(),
            })
        }

        async fn supports_project_creation(
            &self,
            _runtime: &SelectedRuntime,
        ) -> Result<bool, String> {
            Ok(self.state.lock().unwrap().supports_projects)
        }

        async fn launch(
            &self,
            _runtime: &SelectedRuntime,
            _cwd: &Path,
        ) -> Result<Box<dyn CreationSession>, StdioRequestError> {
            let delay = {
                let mut state = self.state.lock().unwrap();
                state.launches += 1;
                state.launch_delay_ms
            };
            tokio::time::sleep(Duration::from_millis(delay)).await;
            let replace_directory = self
                .state
                .lock()
                .unwrap()
                .replace_directory_after_launch
                .take();
            if let Some(path) = replace_directory {
                let moved = path.with_file_name(format!(
                    "{}-moved",
                    path.file_name().unwrap().to_string_lossy()
                ));
                std::fs::rename(&path, moved)
                    .map_err(|error| StdioRequestError::NotSent(error.to_string()))?;
                std::fs::create_dir(&path)
                    .map_err(|error| StdioRequestError::NotSent(error.to_string()))?;
            }
            Ok(Box::new(FakeSession {
                state: self.state.clone(),
            }))
        }

        fn open_thread(&self, _thread_id: Uuid) -> bool {
            self.state.lock().unwrap().opens += 1;
            true
        }
    }

    #[async_trait::async_trait]
    impl CreationSession for FakeSession {
        async fn catalog(
            &mut self,
            scope: &str,
            _cwd: Option<&std::path::Path>,
        ) -> anyhow::Result<bridge_codex::catalog::creation::CreationCatalog> {
            let state = self.state.lock().unwrap();
            anyhow::ensure!(state.supports_creation_models);
            Ok(bridge_codex::catalog::creation::CreationCatalog {
                catalog: FakeModelCatalog::value(),
                provider: "magpie".into(),
                identity: format!("verified-{scope}"),
            })
        }

        async fn request(
            &mut self,
            method: &str,
            params: Value,
        ) -> Result<Value, StdioRequestError> {
            let mut state = self.state.lock().unwrap();
            state.methods.push((method.into(), params.clone()));
            if state.fail_once.as_deref() == Some(method) {
                state.fail_once = None;
                return Err(StdioRequestError::Unknown("injected unknown result".into()));
            }
            match method {
                "thread/start" => {
                    state.cwd = params["cwd"].as_str().map(str::to_owned);
                    state.project_id = params["projectId"].as_str().map(str::to_owned);
                    let mut result = json!({
                        "thread":{"id":state.thread_id,"historyMode":params["historyMode"],"turns":[],
                            "section":{"id":"inbox"},"projectId":state.project_id,
                            "cwd":state.cwd,"modelProvider":"magpie"},
                        "model":params["model"], "modelProvider":"magpie", "cwd":state.cwd,
                        "reasoningEffort":params["config"]["model_reasoning_effort"]
                    });
                    if state.fail_once.as_deref() == Some("old-history") {
                        result["thread"]["historyMode"] = json!("legacy");
                        state.fail_once = None;
                    }
                    if state.fail_once.as_deref() == Some("different-model") {
                        result["model"] = json!("different");
                        state.fail_once = None;
                    }
                    Ok(result)
                }
                "project/list" => {
                    let page = if state.project_pages.is_empty() {
                        None
                    } else if params["cursor"].is_null() {
                        state.project_pages.first().cloned()
                    } else {
                        state.project_pages.get(1).cloned()
                    };
                    Ok(page.unwrap_or_else(
                        || json!({"data":state.projects.clone(),"nextCursor":null}),
                    ))
                }
                "config/read" => {
                    let cwd = params["cwd"].as_str().unwrap_or_default();
                    let trust_level = if state.trusted {
                        "trusted"
                    } else {
                        "untrusted"
                    };
                    Ok(
                        json!({"config":{"projects":{(cwd):{"trust_level":trust_level}}},
                        "layers":state.config_layers.clone()}),
                    )
                }
                "config/batchWrite" => {
                    state.trusted = true;
                    Ok(json!({"status":"ok"}))
                }
                "thread/name/set" => {
                    state.title = params["name"].as_str().map(str::to_owned);
                    Ok(json!({}))
                }
                "thread/section/move" => {
                    assert_eq!(params["sectionId"], "inbox");
                    Ok(json!({}))
                }
                "thread/read" => {
                    assert_eq!(
                        params,
                        json!({"threadId":state.thread_id,"includeTurns":false})
                    );
                    Ok(json!({"thread":{
                        "id":state.thread_id,
                        "cwd":state.cwd,
                        "modelProvider":"magpie",
                        "historyMode":"paginated",
                        "section":{"id":"inbox"},
                        "projectId":state.project_id,
                        "name":state.title,
                        "turns":[]
                    }}))
                }
                "thread/turns/list" => {
                    assert_eq!(
                        params,
                        json!({"threadId":state.thread_id,"sortDirection":"desc","limit":1,"itemsView":"notLoaded"})
                    );
                    if state.fail_once.as_deref() == Some("nonempty") {
                        return Ok(
                            json!({"data":[{"status":"completed","id":"unexpected","itemsView":"notLoaded","items":[]}]}),
                        );
                    }
                    Ok(json!({"data":[],"nextCursor":null}))
                }
                _ => Err(StdioRequestError::Unknown("unexpected fake method".into())),
            }
        }

        async fn close(self: Box<Self>) -> Result<(), StdioRequestError> {
            self.state.lock().unwrap().closes += 1;
            Ok(())
        }
    }

    struct ApiFixture {
        _temp: tempfile::TempDir,
        service: Arc<Gateway>,
        cookie: String,
        csrf: String,
        transfer_usage: Arc<TransferUsageStore>,
        fake: FakeFactory,
        catalog: FakeModelCatalog,
        wsl_inventory: FakeWslInventory,
        remote: Option<FakeRemoteFactory>,
    }

    #[derive(Clone)]
    struct FakeWslInventory {
        supported: Arc<AtomicBool>,
        result: Arc<StdMutex<Result<Vec<String>, String>>>,
    }

    impl FakeWslInventory {
        fn new() -> Self {
            Self {
                supported: Arc::new(AtomicBool::new(true)),
                result: Arc::new(StdMutex::new(Ok(vec!["Ubuntu".into()]))),
            }
        }

        fn set_result(&self, result: Result<Vec<String>, &str>) {
            *self.result.lock().unwrap() = result.map_err(str::to_owned);
        }
    }

    #[async_trait::async_trait]
    impl bridge_app::WslDistributionInventory for FakeWslInventory {
        fn supported(&self) -> bool {
            self.supported.load(Ordering::Acquire)
        }

        async fn running_distributions(&self) -> anyhow::Result<Vec<String>> {
            self.result
                .lock()
                .unwrap()
                .clone()
                .map_err(anyhow::Error::msg)
        }
    }

    type SkillCatalogCall = (Uuid, String, u32, u16, Vec<String>, bool);

    #[derive(Clone)]
    struct FakeModelCatalog {
        calls: Arc<StdMutex<Vec<Uuid>>>,
        skill_calls: Arc<StdMutex<Vec<SkillCatalogCall>>>,
        unavailable: Arc<AtomicBool>,
    }

    impl FakeModelCatalog {
        fn new() -> Self {
            Self {
                calls: Arc::new(StdMutex::new(Vec::new())),
                skill_calls: Arc::new(StdMutex::new(Vec::new())),
                unavailable: Arc::new(AtomicBool::new(false)),
            }
        }

        fn value() -> ModelCatalog {
            ModelCatalog {
                kind: "models".into(),
                models: vec![Model {
                    id: "xmy:日卡/deepseek-v4.1-flash".into(),
                    name: "DeepSeek Flash (日卡)".into(),
                    description: String::new(),
                    efforts: vec!["high".into()],
                    default_effort: Some("high".into()),
                    is_default: true,
                    fast_tier: None,
                    default_service_tier: None,
                }],
                model_source: ModelSource::Magpie,
                current_model: Some("xmy:日卡/deepseek-v4.1-flash".into()),
                current_effort: Some("high".into()),
                model_error: None,
                fast_mode: FastMode { allowed: false },
            }
        }
    }

    #[derive(Clone)]
    struct FakeRemoteLibrary {
        calls: Arc<StdMutex<Vec<String>>>,
        unavailable: Arc<AtomicBool>,
        history_text: Arc<StdMutex<String>>,
        diagnostics_threads: Arc<StdMutex<Vec<Option<Uuid>>>>,
        diagnostics_active: Arc<AtomicUsize>,
        diagnostics_peak: Arc<AtomicUsize>,
        diagnostics_delay_ms: Arc<AtomicUsize>,
        diagnostics_unavailable: Arc<AtomicBool>,
        diagnostics_store_unavailable: Arc<AtomicBool>,
    }

    impl FakeRemoteLibrary {
        fn new() -> Self {
            Self {
                calls: Arc::new(StdMutex::new(Vec::new())),
                unavailable: Arc::new(AtomicBool::new(false)),
                history_text: Arc::new(StdMutex::new("Remote reply".into())),
                diagnostics_threads: Arc::new(StdMutex::new(Vec::new())),
                diagnostics_active: Arc::new(AtomicUsize::new(0)),
                diagnostics_peak: Arc::new(AtomicUsize::new(0)),
                diagnostics_delay_ms: Arc::new(AtomicUsize::new(0)),
                diagnostics_unavailable: Arc::new(AtomicBool::new(false)),
                diagnostics_store_unavailable: Arc::new(AtomicBool::new(false)),
            }
        }

        fn discovery_report() -> DiscoveryDiagnostics {
            DiscoveryDiagnostics::completed(
                DiscoveryHomeSource::Environment,
                DiscoveryCounts {
                    desktop: 1,
                    cli: 2,
                    ide: 0,
                    other: 3,
                    subagent: 1,
                    visible: 3,
                    archived: 1,
                },
                DiscoverySchema {
                    originator: true,
                    source: true,
                    thread_source: true,
                    rollout_path: true,
                },
                None,
            )
        }

        fn session() -> Session {
            Session {
                id: Uuid::from_u128(0x200),
                title: "Remote session".into(),
                cwd: "/remote/project".into(),
                source: Source::Cli,
                model_provider: "magpie".into(),
                updated_at: 123,
            }
        }

        fn result<T>(&self, method: &str, value: T) -> anyhow::Result<T> {
            self.calls.lock().unwrap().push(method.into());
            if self.unavailable.load(Ordering::Acquire) {
                anyhow::bail!("injected remote offline state");
            }
            Ok(value)
        }
    }

    #[async_trait::async_trait]
    impl bridge_app::Library for FakeRemoteLibrary {
        async fn subagents(
            &self,
            thread: Uuid,
            agent: Option<Uuid>,
        ) -> anyhow::Result<bridge_domain::subagents::Subagents> {
            anyhow::ensure!(agent.is_none(), "unknown child");
            self.result(
                "subagents",
                bridge_domain::subagents::Subagents::Tree {
                    thread,
                    agents: vec![],
                    limited: false,
                },
            )
        }

        async fn list(&self, _search: Search) -> anyhow::Result<Page> {
            self.result(
                "list",
                Page {
                    sessions: vec![Self::session()],
                    available_sources: vec![Source::Cli],
                    has_more: false,
                },
            )
        }

        async fn history(&self, _thread: Uuid, _limit: u16) -> anyhow::Result<History> {
            let text = self.history_text.lock().unwrap().clone();
            self.result(
                "history",
                History {
                    session: Self::session(),
                    turns: vec![Turn {
                        id: "remote-turn".into(),
                        items: vec![Message::AgentMessage {
                            id: "remote-message".into(),
                            text,
                        }],
                    }],
                    has_more: false,
                },
            )
        }

        async fn history_page(
            &self,
            _thread: Uuid,
            before: Option<String>,
            _limit: u16,
        ) -> anyhow::Result<HistoryPage> {
            self.result(
                "history_page",
                HistoryPage {
                    session: Self::session(),
                    rollout_id: None,
                    context_usage: None,
                    rows: vec![HistoryRow {
                        key: "remote-key".into(),
                        id: "remote-message".into(),
                        turn_id: "remote-turn".into(),
                        role: HistoryRole::Assistant,
                        phase: None,
                        context: Default::default(),
                        text: "Remote reply".into(),
                        version: "remote-version".into(),
                        order: 1,
                        cursor: "remote-cursor".into(),
                        truncated: false,
                        body_chars: None,
                        body_hash: None,
                        images: vec![],
                        activity: None,
                    }],
                    epoch: "remote-epoch".into(),
                    before,
                    has_more: false,
                    reset: false,
                },
            )
        }

        async fn history_detail(
            &self,
            _thread: Uuid,
            key: String,
            version: String,
            offset: usize,
        ) -> anyhow::Result<HistoryDetail> {
            self.result(
                "history_detail",
                HistoryDetail {
                    key,
                    version,
                    offset,
                    next: None,
                    text: "Remote reply".into(),
                    images: vec![],
                    activity_input_length: None,
                    activity_output_offset: None,
                },
            )
        }
    }

    #[async_trait::async_trait]
    impl bridge_app::ModelCatalogReader for FakeRemoteLibrary {
        async fn models(&self, thread: Uuid) -> anyhow::Result<ModelCatalog> {
            anyhow::ensure!(thread == Self::session().id, "wrong remote thread");
            self.result("model_catalog", FakeModelCatalog::value())
        }
    }

    #[async_trait::async_trait]
    impl bridge_app::SessionObserver for FakeRemoteLibrary {
        async fn observe(&self, thread: Uuid) -> anyhow::Result<SessionObservation> {
            anyhow::ensure!(thread == Self::session().id, "wrong remote thread");
            self.result(
                "observe",
                SessionObservation {
                    loaded: true,
                    reason: None,
                    thread_id: Some(thread),
                    source: Some(Source::Cli),
                    provider: Some("magpie".into()),
                    cwd: Some("/remote/project".into()),
                    proxy_generation: None,
                    owner_verified: Some(false),
                    status: Some("idle".into()),
                },
            )
        }
    }

    #[async_trait::async_trait]
    impl DiscoveryDiagnosticsReader for FakeRemoteLibrary {
        async fn discovery_diagnostics(
            &self,
            thread: Option<Uuid>,
        ) -> anyhow::Result<DiscoveryDiagnostics> {
            self.calls
                .lock()
                .unwrap()
                .push("discovery_diagnostics".into());
            self.diagnostics_threads.lock().unwrap().push(thread);
            let active = self.diagnostics_active.fetch_add(1, Ordering::SeqCst) + 1;
            self.diagnostics_peak.fetch_max(active, Ordering::SeqCst);
            let delay = self.diagnostics_delay_ms.load(Ordering::SeqCst);
            if delay > 0 {
                tokio::time::sleep(Duration::from_millis(delay as u64)).await;
            }
            self.diagnostics_active.fetch_sub(1, Ordering::SeqCst);
            if self.unavailable.load(Ordering::SeqCst)
                || self.diagnostics_unavailable.load(Ordering::SeqCst)
            {
                anyhow::bail!("injected remote diagnostics failure");
            }
            if self.diagnostics_store_unavailable.load(Ordering::SeqCst) {
                return Ok(DiscoveryDiagnostics::unavailable(
                    DiscoveryPhase::Store,
                    DiscoveryReason::StoreReadFailed,
                ));
            }
            Ok(Self::discovery_report())
        }
    }

    #[derive(Clone)]
    struct FakeRemoteFactory {
        library: FakeRemoteLibrary,
        aliases: Arc<StdMutex<Vec<String>>>,
        writer_calls: Arc<StdMutex<Vec<(Uuid, String, Uuid)>>>,
        diagnostics_unavailable_aliases: Arc<StdMutex<HashSet<String>>>,
        diagnostics_store_unavailable_aliases: Arc<StdMutex<HashSet<String>>>,
    }

    impl FakeRemoteFactory {
        fn new() -> Self {
            Self {
                library: FakeRemoteLibrary::new(),
                aliases: Arc::new(StdMutex::new(Vec::new())),
                writer_calls: Arc::new(StdMutex::new(Vec::new())),
                diagnostics_unavailable_aliases: Arc::new(StdMutex::new(HashSet::new())),
                diagnostics_store_unavailable_aliases: Arc::new(StdMutex::new(HashSet::new())),
            }
        }
    }

    impl bridge_app::RemoteLibraryFactory for FakeRemoteFactory {
        fn open(&self, alias: &str) -> anyhow::Result<Arc<dyn bridge_app::RemoteLibrary>> {
            self.aliases.lock().unwrap().push(alias.to_owned());
            let mut library = self.library.clone();
            library.diagnostics_unavailable = Arc::new(AtomicBool::new(
                self.diagnostics_unavailable_aliases
                    .lock()
                    .unwrap()
                    .contains(alias),
            ));
            library.diagnostics_store_unavailable = Arc::new(AtomicBool::new(
                self.diagnostics_store_unavailable_aliases
                    .lock()
                    .unwrap()
                    .contains(alias),
            ));
            Ok(Arc::new(library))
        }
    }

    impl bridge_app::WslRemoteLibraryFactory for FakeRemoteFactory {
        fn open_wsl(
            &self,
            _distribution: &str,
            _user: &str,
            _codex_home: &str,
        ) -> anyhow::Result<Arc<dyn bridge_app::RemoteLibrary>> {
            Ok(Arc::new(self.library.clone()))
        }
    }

    struct FakeRemoteWriter {
        calls: Arc<StdMutex<Vec<(Uuid, String, Uuid)>>>,
    }

    #[async_trait::async_trait]
    impl bridge_app::RemoteWriter for FakeRemoteWriter {
        async fn stop(
            &self,
            thread: Uuid,
            turn: String,
            request: Uuid,
        ) -> anyhow::Result<Delivery> {
            self.calls.lock().unwrap().push((thread, turn, request));
            Ok(Delivery::Accepted)
        }

        async fn send_text(
            &self,
            thread: Uuid,
            request: Uuid,
            text: String,
        ) -> anyhow::Result<Delivery> {
            self.calls
                .lock()
                .unwrap()
                .push((thread, format!("send:{text}"), request));
            Ok(Delivery::Accepted)
        }
    }

    impl bridge_app::WslRemoteWriterFactory for FakeRemoteFactory {
        fn open_wsl_writer(
            &self,
            _distribution: &str,
            _user: &str,
            _codex_home: &str,
        ) -> anyhow::Result<Arc<dyn bridge_app::RemoteWriter>> {
            Ok(Arc::new(FakeRemoteWriter {
                calls: self.writer_calls.clone(),
            }))
        }
    }

    #[async_trait::async_trait]
    impl bridge_app::ModelCatalogReader for FakeModelCatalog {
        async fn models(&self, thread: Uuid) -> anyhow::Result<ModelCatalog> {
            self.calls.lock().unwrap().push(thread);
            if self.unavailable.load(Ordering::Acquire) {
                anyhow::bail!("native model catalog unavailable");
            }
            Ok(Self::value())
        }
    }

    #[async_trait::async_trait]
    impl bridge_app::SkillCatalogReader for FakeModelCatalog {
        async fn skills(
            &self,
            thread: Uuid,
            query: String,
            offset: u32,
            limit: u16,
            ids: Vec<String>,
            refresh: bool,
        ) -> anyhow::Result<SkillCatalog> {
            self.skill_calls
                .lock()
                .unwrap()
                .push((thread, query, offset, limit, ids, refresh));
            if self.unavailable.load(Ordering::Acquire) {
                anyhow::bail!("native Skill catalog unavailable");
            }
            Ok(SkillCatalog {
                kind: "skills".into(),
                skills: vec![Skill {
                    id: "skill-id".into(),
                    path: "/fixture/SKILL.md".into(),
                    name: "fixture".into(),
                    description: "fixture description".into(),
                    scope: Some("user".into()),
                    display_name: "Fixture Skill".into(),
                }],
                selected_skills: vec![Skill {
                    id: "skill-id".into(),
                    path: "/fixture/SKILL.md".into(),
                    name: "fixture".into(),
                    description: "fixture description".into(),
                    scope: Some("user".into()),
                    display_name: "Fixture Skill".into(),
                }],
                errors: vec![],
                total: 1,
                offset: offset as usize,
                limit: limit as usize,
                cache: SkillCatalogCache {
                    state: "fresh".into(),
                    updated_at: 123,
                    bucket_id: None,
                    background_refresh: false,
                },
            })
        }
    }

    fn api_fixture(fail_once: Option<&str>) -> ApiFixture {
        api_fixture_in(tempfile::tempdir().unwrap(), fail_once)
    }

    fn api_fixture_in(temp: tempfile::TempDir, fail_once: Option<&str>) -> ApiFixture {
        api_fixture_with_native_home(temp, fail_once, None)
    }

    fn api_fixture_with_native_home(
        temp: tempfile::TempDir,
        fail_once: Option<&str>,
        native_home: Option<&Path>,
    ) -> ApiFixture {
        let home = temp.path().join("codex-home");
        std::fs::create_dir_all(&home).unwrap();
        let executable = temp.path().join("fake-codex-runtime");
        std::fs::write(&executable, b"fake runtime").unwrap();
        let directory = Directory::open(temp.path().join("profile")).unwrap();
        let profile = Profile::new(home.clone(), 0, "a-long-test-password").unwrap();
        directory.initialize(&profile).unwrap();
        let instance = Uuid::new_v4();
        let transfer_usage = Arc::new(TransferUsageStore::open(&directory).unwrap());
        let auth = Auth::new(instance).with_transfer_usage(transfer_usage.clone());
        let (cookie, csrf) = auth
            .create(
                &HeaderMap::new(),
                profile.session_hours,
                IpAddr::V4(std::net::Ipv4Addr::LOCALHOST),
                LoginProof::VerifiedPassword,
            )
            .unwrap();
        let cookie = cookie.split(';').next().unwrap().to_owned();
        let codex = Arc::new(bridge_codex::Codex::new(home));
        let library: Arc<dyn bridge_app::Library> = codex.clone();
        let catalog = FakeModelCatalog::new();
        let wsl_inventory = FakeWslInventory::new();
        let shutdown = CancellationToken::new();
        let codex_enabled = Arc::new(AtomicBool::new(profile.codex_enabled));
        let profile_write_lock = Arc::new(Mutex::new(()));
        let factory = FakeFactory {
            state: Arc::new(StdMutex::new(FakeState {
                methods: Vec::new(),
                thread_id: Uuid::new_v4(),
                cwd: None,
                project_id: None,
                title: None,
                projects: Vec::new(),
                project_pages: Vec::new(),
                trusted: true,
                config_layers: vec![json!({
                    "name":{"type":"user","profile":null},
                    "disabledReason":null,
                    "version":"config-version-1"
                })],
                supports_projects: true,
                supports_creation_models: false,
                fail_once: fail_once.map(str::to_owned),
                launches: 0,
                closes: 0,
                opens: 0,
                launch_delay_ms: 0,
                replace_directory_after_launch: None,
            })),
            executable,
        };
        let claude = Arc::new(bridge_providers::ClaudeCliStore::new(
            directory.root().join("claude-profile"),
            "fixture",
        ));
        let antigravity = Arc::new(antigravity::History::new(
            native_home.unwrap_or(temp.path()),
            None,
        ));
        let deepseek = Arc::new(deepseek::History::from_binding(
            &temp
                .path()
                .join("home/profiles/selected/codex-mobile-bridge/binding.json"),
            None,
        ));
        let zcode = Arc::new(zcode::History::new(temp.path(), None));
        let service = Arc::new(Gateway {
            directory: directory.clone(),
            pins: super::pins::local(&directory, &profile),
            session_display: Arc::new(bridge_app::DisplayMetadata::new(directory.root())),
            native_projects: Arc::new(bridge_app::OrganizationCommands::new(directory.root())),
            profile,
            codex_enabled,
            profile_write_lock,
            instance,
            origin: "http://127.0.0.1:18765".into(),
            local_management: true,
            display_id: auth.gateway_id(),
            auth: Arc::new(auth),
            account_usage: Arc::default(),
            outlook: Arc::new(Mutex::new(crate::accounts::outlook::Outlook::open(
                &directory,
            ))),
            display: Arc::new(Mutex::new(
                bridge_storage::DisplayPreferences::open(&directory).unwrap(),
            )),
            library,
            history_scans: Default::default(),
            codex_images: Default::default(),
            remote_library_factory: None,
            wsl_remote_library_factory: None,
            wsl_remote_writer_factory: None,
            wsl_inventory: Arc::new(wsl_inventory.clone()),
            wsl_targets: Arc::new(bridge_storage::WslTargetRegistry::open(&directory).unwrap()),
            remote_slots: Arc::new(tokio::sync::Semaphore::new(4)),
            download_slots: Arc::new(tokio::sync::Semaphore::new(2)),
            catalog_reader: Arc::new(catalog.clone()),
            skill_catalog_reader: Arc::new(catalog.clone()),
            codex: codex.clone(),
            claude: claude.clone(),
            claude_controls: Default::default(),
            zcode: zcode.clone(),
            antigravity: antigravity.clone(),
            antigravity_images: Default::default(),
            antigravity_controls: Default::default(),
            deepseek: deepseek.clone(),
            deepseek_controls: Default::default(),
            deepseek_images: Default::default(),
            #[cfg(target_os = "linux")]
            harness: Default::default(),
            receipts: Arc::new(Journal::open(&directory).unwrap()),
            project_registry: Arc::new(bridge_storage::ProjectRegistry::open(&directory).unwrap()),
            cli_project_registry: Arc::new(
                bridge_storage::ProjectRegistry::open_cli(&directory).unwrap(),
            ),
            profile_root: directory.root().to_path_buf(),
            uploads: Arc::new(crate::uploads::UploadStore::new(directory.root())),
            creation_factory: Arc::new(factory.clone()),
            creation_slots: Arc::new(tokio::sync::Semaphore::new(1)),
            live_sessions: Arc::new(RwLock::new(std::collections::HashMap::new())),
            codex_predictions: Default::default(),
            delete_locks: Arc::new(Mutex::new(std::collections::HashMap::new())),
            async_question_locks: Arc::new(Mutex::new(std::collections::HashMap::new())),
            resume_lock: Arc::new(Mutex::new(())),
            updates: Updates::new(
                codex,
                claude,
                zcode,
                antigravity,
                deepseek,
                shutdown.clone(),
                0,
            ),
            mobile_updates: crate::mobile_updates::MobileUpdates::new(
                directory.root(),
                shutdown.clone(),
            ),
            mobile_events: crate::mobile_events::MobileEvents::new(directory.root()),
            notification_lock: Arc::new(Mutex::new(())),
            notification_wakeup: Arc::new(tokio::sync::Notify::new()),
            system_notifications: Default::default(),
            shutdown,
            terminals: Arc::new(crate::terminals::TerminalManager::default()),
        });
        ApiFixture {
            _temp: temp,
            service,
            cookie,
            csrf,
            transfer_usage,
            fake: factory,
            catalog,
            wsl_inventory,
            remote: None,
        }
    }

    fn api_fixture_with_remote(fail_once: Option<&str>) -> ApiFixture {
        let mut fixture = api_fixture(fail_once);
        let factory = FakeRemoteFactory::new();
        Arc::get_mut(&mut fixture.service)
            .expect("remote fixture service has a unique owner")
            .remote_library_factory = Some(Arc::new(factory.clone()));
        fixture.remote = Some(factory);
        fixture
    }

    fn api_fixture_with_wsl() -> ApiFixture {
        let mut fixture = api_fixture(None);
        let factory = FakeRemoteFactory::new();
        Arc::get_mut(&mut fixture.service)
            .expect("WSL fixture service has a unique owner")
            .wsl_remote_library_factory = Some(Arc::new(factory.clone()));
        Arc::get_mut(&mut fixture.service)
            .expect("WSL fixture service has a unique owner")
            .wsl_remote_writer_factory = Some(Arc::new(factory.clone()));
        fixture.remote = Some(factory);
        fixture
    }

    fn seed_codex_history(fixture: &ApiFixture, thread: Uuid) {
        use std::io::Write;

        let home = &fixture.service.profile.codex_home;
        let sessions = home.join("sessions");
        std::fs::create_dir_all(&sessions).unwrap();
        let rollout = sessions.join(format!("{thread}.jsonl"));
        let mut file = std::fs::File::create(&rollout).unwrap();
        writeln!(
            file,
            "{}",
            json!({"type":"session_meta","payload":{"id":thread.to_string()}})
        )
        .unwrap();
        for number in 0..5 {
            let turn_id = format!("turn-{number}");
            writeln!(
                file,
                "{}",
                json!({"type":"event_msg","payload":{"type":"task_started","turn_id":turn_id}})
            )
            .unwrap();
            for (role, id, kind, text) in [
                (
                    "user",
                    format!("user-{number}"),
                    "input_text",
                    format!("question-{number}"),
                ),
                (
                    "assistant",
                    format!("assistant-{number}"),
                    "output_text",
                    format!(
                        "answer-{number}{}",
                        "x".repeat(if number == 4 { 7_000 } else { 0 })
                    ),
                ),
            ] {
                writeln!(
                    file,
                    "{}",
                    json!({"type":"response_item","payload":{"type":"message","id":id,"role":role,"content":[{"type":kind,"text":text}]}})
                )
                .unwrap();
            }
        }
        drop(file);

        let database = rusqlite::Connection::open(home.join("state_fixture.sqlite")).unwrap();
        database
            .execute_batch(
                "CREATE TABLE threads (
                    id TEXT PRIMARY KEY,
                    cwd TEXT NOT NULL,
                    archived INTEGER NOT NULL,
                    rollout_path TEXT NOT NULL,
                    updated_at INTEGER NOT NULL,
                    title TEXT,
                    source TEXT,
                    model_provider TEXT
                );",
            )
            .unwrap();
        database
            .execute(
                "INSERT INTO threads (id,cwd,archived,rollout_path,updated_at,title,source,model_provider)
                 VALUES (?1,?2,0,?3,1,'fixture','cli','openai')",
                rusqlite::params![
                    thread.to_string(),
                    home.to_string_lossy(),
                    rollout.to_string_lossy()
                ],
            )
            .unwrap();
    }

    fn seed_managed_ssh_hosts(fixture: &ApiFixture, hosts: Value) {
        let database = fixture
            .service
            .profile
            .codex_home
            .join(".codex-global-state.sqlite");
        let connection = rusqlite::Connection::open(database).unwrap();
        connection
            .execute_batch(
                "CREATE TABLE settings(scope TEXT NOT NULL, key TEXT NOT NULL, value TEXT NOT NULL);",
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO settings VALUES('global','codex-managed-remote-connections',?1)",
                [hosts.to_string()],
            )
            .unwrap();
    }

    fn seed_diagnostics_local(fixture: &ApiFixture, thread: Uuid) {
        let database = rusqlite::Connection::open(
            fixture
                .service
                .profile
                .codex_home
                .join("state_diagnostics.sqlite"),
        )
        .unwrap();
        database
            .execute_batch(
                "CREATE TABLE threads (
                    id TEXT PRIMARY KEY,
                    originator TEXT,
                    source TEXT,
                    thread_source TEXT,
                    archived INTEGER,
                    rollout_path TEXT
                );",
            )
            .unwrap();
        database
            .execute(
                "INSERT INTO threads VALUES (?1, 'codex-tui', 'cli', 'cli', 0, NULL)",
                [thread.to_string()],
            )
            .unwrap();
    }

    fn replace_managed_ssh_hosts(fixture: &ApiFixture, hosts: Value) {
        let database = rusqlite::Connection::open(
            fixture
                .service
                .profile
                .codex_home
                .join(".codex-global-state.sqlite"),
        )
        .unwrap();
        database
            .execute(
                "UPDATE settings SET value=?1 WHERE scope='global' AND key='codex-managed-remote-connections'",
                [hosts.to_string()],
            )
            .unwrap();
    }

    async fn api_request(
        fixture: &ApiFixture,
        method: Method,
        uri: &str,
        body: Value,
    ) -> (StatusCode, Value) {
        let (status, _, value) = api_request_with_headers(fixture, method, uri, body).await;
        (status, value)
    }

    async fn api_request_with_headers(
        fixture: &ApiFixture,
        method: Method,
        uri: &str,
        body: Value,
    ) -> (StatusCode, HeaderMap, Value) {
        let mut builder = Request::builder()
            .method(method.clone())
            .uri(uri)
            .header("host", "127.0.0.1:18765")
            .header("cookie", &fixture.cookie);
        if method != Method::GET {
            builder = builder
                .header("origin", "http://127.0.0.1:18765")
                .header("x-csrf-token", &fixture.csrf)
                .header("content-type", "application/json");
        }
        let body = if method == Method::GET {
            Body::empty()
        } else {
            Body::from(body.to_string())
        };
        let response = router(fixture.service.clone())
            .oneshot(builder.body(body).unwrap())
            .await
            .unwrap();
        let status = response.status();
        let headers = response.headers().clone();
        // History body windows contain up to 16 Unicode blocks plus JSON framing.
        let bytes = to_bytes(response.into_body(), 2 * 1024 * 1024)
            .await
            .unwrap();
        (
            status,
            headers,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    async fn health_request(
        fixture: &ApiFixture,
        host: &str,
        origin: Option<&str>,
        fetch_site: Option<&str>,
        peer: std::net::SocketAddr,
    ) -> StatusCode {
        let mut builder = Request::builder().method(Method::GET).uri("/api/health");
        builder = builder.header(header::HOST, host);
        if let Some(origin) = origin {
            builder = builder.header(header::ORIGIN, origin);
        }
        if let Some(fetch_site) = fetch_site {
            builder = builder.header("sec-fetch-site", fetch_site);
        }
        let mut request = builder.body(Body::empty()).unwrap();
        request.extensions_mut().insert(ConnectInfo(peer));
        router(fixture.service.clone())
            .oneshot(request)
            .await
            .unwrap()
            .status()
    }

    fn seed_git_session(fixture: &ApiFixture, thread: Uuid, cwd: &Path) {
        use std::io::Write;

        let home = &fixture.service.profile.codex_home;
        let sessions = home.join("sessions");
        std::fs::create_dir_all(&sessions).unwrap();
        let rollout = sessions.join(format!("{thread}.jsonl"));
        let mut file = std::fs::File::create(&rollout).unwrap();
        writeln!(
            file,
            "{}",
            json!({"type":"session_meta","payload":{"id":thread}})
        )
        .unwrap();
        drop(file);

        let database = rusqlite::Connection::open(home.join("state_git.sqlite")).unwrap();
        database
            .execute_batch(
                "CREATE TABLE threads (
                    id TEXT PRIMARY KEY,
                    cwd TEXT NOT NULL,
                    archived INTEGER NOT NULL,
                    rollout_path TEXT NOT NULL,
                    updated_at INTEGER NOT NULL,
                    title TEXT,
                    source TEXT,
                    model_provider TEXT,
                    originator TEXT
                );",
            )
            .unwrap();
        database
            .execute(
                "INSERT INTO threads (id,cwd,archived,rollout_path,updated_at,title,source,model_provider,originator)
                 VALUES (?1,?2,0,?3,1,'fixture','cli','openai','codex-tui')",
                rusqlite::params![
                    thread.to_string(),
                    cwd.to_string_lossy(),
                    rollout.to_string_lossy()
                ],
            )
            .unwrap();
    }

    fn initialize_git_project(root: &Path) {
        fn run(root: &Path, args: &[&str]) {
            let output = std::process::Command::new("git")
                .arg("-C")
                .arg(root)
                .args(args)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "git {args:?} failed: {}",
                String::from_utf8_lossy(&output.stderr)
            );
        }

        std::fs::create_dir_all(root).unwrap();
        run(root, &["init", "--quiet"]);
        run(root, &["config", "user.email", "fixture@example.invalid"]);
        run(root, &["config", "user.name", "Fixture"]);
        std::fs::write(root.join("tracked.txt"), "before\n").unwrap();
        run(root, &["add", "tracked.txt"]);
        run(root, &["commit", "--quiet", "-m", "fixture"]);
        std::fs::write(root.join("tracked.txt"), "after\n").unwrap();
        std::fs::write(root.join("untracked.txt"), "new\n").unwrap();
    }

    #[tokio::test]
    async fn health_route_is_loopback_only_and_does_not_require_login() {
        let fixture = api_fixture(None);
        let (status, value) = api_request(&fixture, Method::GET, "/api/health", Value::Null).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(value["service"], "codex-mobile-bridge");
        assert_eq!(value["instanceId"], fixture.service.instance.to_string());
        assert_eq!(value["notifications"], true);

        let localhost = "127.0.0.1:18765";
        let peer = "127.0.0.1:50000".parse().unwrap();
        assert_eq!(
            health_request(&fixture, "127.0.0.1:18766", None, None, peer).await,
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            health_request(
                &fixture,
                localhost,
                Some("http://127.0.0.1:18765"),
                None,
                peer
            )
            .await,
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            health_request(&fixture, localhost, None, Some("cross-site"), peer).await,
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            health_request(
                &fixture,
                localhost,
                None,
                None,
                "192.0.2.10:50000".parse().unwrap()
            )
            .await,
            StatusCode::FORBIDDEN
        );
    }

    #[tokio::test]
    async fn subagents_require_the_selected_host_login_and_read_only_route() {
        let fixture = api_fixture_with_remote(None);
        seed_managed_ssh_hosts(
            &fixture,
            json!([{"hostId":"remote:one","alias":"alice@build.example"}]),
        );
        let thread = Uuid::new_v4();
        seed_codex_history(&fixture, thread);
        let route = format!("/api/sessions/{thread}/subagents");
        let unauthenticated = router(fixture.service.clone())
            .oneshot(
                Request::builder()
                    .uri(&route)
                    .header(header::HOST, "127.0.0.1:18765")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(unauthenticated.status(), StatusCode::UNAUTHORIZED);
        let (status, list) = api_request(&fixture, Method::GET, &route, Value::Null).await;
        assert_eq!(status, StatusCode::OK, "{list}");
        assert_eq!(list["agents"], json!([]));
        for query in [
            "?path=file",
            "?id=bad",
            "?host=local&host=remote:one",
            "?entry=unknown",
        ] {
            let (status, _) = api_request(
                &fixture,
                Method::GET,
                &format!("{route}{query}"),
                Value::Null,
            )
            .await;
            assert_eq!(status, StatusCode::BAD_REQUEST);
        }
        assert_eq!(
            api_request(&fixture, Method::POST, &route, json!({}))
                .await
                .0,
            StatusCode::METHOD_NOT_ALLOWED
        );
        let ssh = format!("{route}?host=remote%3Aone");
        let remote = &fixture.remote.as_ref().unwrap().library;
        assert_eq!(
            api_request(&fixture, Method::GET, &ssh, Value::Null)
                .await
                .0,
            StatusCode::OK
        );
        remote.unavailable.store(true, Ordering::Release);
        assert_eq!(
            api_request(&fixture, Method::GET, &ssh, Value::Null)
                .await
                .0,
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            *remote.calls.lock().unwrap(),
            vec!["subagents", "subagents"]
        );
        fixture
            .service
            .codex_enabled
            .store(false, Ordering::Release);
        assert_eq!(
            api_request(&fixture, Method::GET, &route, Value::Null)
                .await
                .0,
            StatusCode::SERVICE_UNAVAILABLE
        );
        assert!(fixture.service.live_sessions.read().await.is_empty());
    }

    #[tokio::test]
    async fn message_management_is_authenticated_and_read_only_without_a_live_owner() {
        let fixture = api_fixture(None);
        let thread = Uuid::from_u128(0x101);
        let submission = Uuid::from_u128(0x202);
        let unauthenticated = router(fixture.service.clone())
            .oneshot(
                Request::builder()
                    .uri(format!(
                        "/api/sessions/{thread}/message-management?host=local&id={submission}"
                    ))
                    .header(header::HOST, "127.0.0.1:18765")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(unauthenticated.status(), StatusCode::UNAUTHORIZED);

        let (status, value) = api_request(
            &fixture,
            Method::GET,
            &format!("/api/sessions/{thread}/message-management?host=local&id={submission}"),
            Value::Null,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(value["queue"], json!([]));
        assert_eq!(value["unknown"], json!([]));
        assert_eq!(value["receipts"][0]["status"], "notFound");
        assert_eq!(value["capabilities"]["withdraw"], false);
        assert!(value.get("nativeQueue").is_none());
    }

    #[tokio::test]
    async fn rename_requires_a_stable_request_and_an_explicit_live_owner() {
        let fixture = api_fixture(None);
        let thread = Uuid::from_u128(0x303);
        let request = Uuid::from_u128(0x404);
        let (status, value) = api_request(
            &fixture,
            Method::POST,
            &format!("/api/sessions/{thread}/rename?host=local"),
            json!({"id":request,"title":"Release notes"}),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert!(value["error"].as_str().unwrap_or_default().contains("恢复"));

        let (status, _) = api_request(
            &fixture,
            Method::POST,
            &format!("/api/sessions/{thread}/rename?host=local"),
            json!({"id":request,"title":String::from("\0bad")}),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);

        let (status, _) = api_request(
            &fixture,
            Method::POST,
            &format!("/api/sessions/{thread}/rename?host=local"),
            json!({"id":request,"title":"Release notes","extra":true}),
        )
        .await;
        assert!(matches!(
            status,
            StatusCode::BAD_REQUEST | StatusCode::UNPROCESSABLE_ENTITY
        ));
    }

    #[tokio::test]
    async fn notification_configuration_and_session_policies_use_authenticated_gateway_routes() {
        let fixture = api_fixture(None);
        let thread = Uuid::from_u128(0x100);
        seed_codex_history(&fixture, thread);

        let unauthenticated = router(fixture.service.clone())
            .oneshot(
                Request::builder()
                    .uri("/api/notifications/channels/ntfy")
                    .header(header::HOST, "127.0.0.1:18765")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(unauthenticated.status(), StatusCode::UNAUTHORIZED);

        let (defaults_status, defaults) = api_request(
            &fixture,
            Method::GET,
            "/api/notifications/defaults",
            Value::Null,
        )
        .await;
        assert_eq!(defaults_status, StatusCode::OK);
        assert_eq!(defaults, json!({"requests":true,"completion":true}));

        let (save_status, _) = api_request(
            &fixture,
            Method::POST,
            "/api/notifications/channels/ntfy",
            json!({
                "enabled":true,
                "server":"https://ntfy.example",
                "topic":"fixture",
                "token":"private-test-token"
            }),
        )
        .await;
        assert_eq!(save_status, StatusCode::OK);
        let (visible_status, visible) = api_request(
            &fixture,
            Method::GET,
            "/api/notifications/channels/ntfy",
            Value::Null,
        )
        .await;
        assert_eq!(visible_status, StatusCode::OK);
        assert_eq!(visible["hasToken"], true);
        assert!(visible.get("token").is_none());
        assert!(!visible.to_string().contains("private-test-token"));

        let session_path = format!("/api/sessions/{thread}/notifications");
        let (policy_status, policy) =
            api_request(&fixture, Method::GET, &session_path, Value::Null).await;
        assert_eq!(policy_status, StatusCode::OK);
        assert_eq!(policy["available"], true);
        assert_eq!(policy["requests"], "inherit");
        assert_eq!(policy["completion"], "inherit");

        let (save_policy_status, saved_policy) = api_request(
            &fixture,
            Method::POST,
            &session_path,
            json!({"requests":"on","completion":"off"}),
        )
        .await;
        assert_eq!(save_policy_status, StatusCode::OK);
        assert_eq!(saved_policy["notifyOnRequest"], true);
        assert_eq!(saved_policy["notifyOnCompletion"], false);
        assert_eq!(saved_policy["requests"], "on");
        assert_eq!(saved_policy["completion"], "off");

        let no_csrf = router(fixture.service.clone())
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/notifications/defaults")
                    .header(header::HOST, "127.0.0.1:18765")
                    .header(header::ORIGIN, "http://127.0.0.1:18765")
                    .header("cookie", &fixture.cookie)
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({"requests":false,"completion":false}).to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(no_csrf.status(), StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn live_codex_approval_queues_one_secret_free_ledger_record_and_delivers_to_ntfy() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let fixture = api_fixture(None);
        let thread = Uuid::from_u128(0x100);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let received = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut request = Vec::new();
            let mut chunk = [0u8; 2048];
            let header_end = loop {
                let count = stream.read(&mut chunk).await.unwrap();
                assert!(count > 0);
                request.extend_from_slice(&chunk[..count]);
                if let Some(index) = request.windows(4).position(|row| row == b"\r\n\r\n") {
                    break index + 4;
                }
            };
            let headers = String::from_utf8_lossy(&request[..header_end]).to_ascii_lowercase();
            let content_length = headers
                .lines()
                .find_map(|line| line.strip_prefix("content-length: "))
                .and_then(|value| value.trim().parse::<usize>().ok())
                .unwrap_or_default();
            while request.len() < header_end + content_length {
                let count = stream.read(&mut chunk).await.unwrap();
                assert!(count > 0);
                request.extend_from_slice(&chunk[..count]);
            }
            stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                .await
                .unwrap();
            String::from_utf8_lossy(&request).into_owned()
        });

        bridge_providers::notifications::save_settings(
            fixture.service.profile_root.as_path(),
            &json!({
                "enabled":true,
                "server":format!("http://{address}"),
                "topic":"fixture",
                "token":"private-notification-token"
            }),
        )
        .unwrap();
        crate::notifications::on_codex_event(
            fixture.service.clone(),
            thread,
            &json!({
                "method":"item/commandExecution/requestApproval",
                "id":"request-1",
                "params":{"threadId":thread,"turnId":"turn-1","itemId":"item-1","startedAtMs":1,"kind":"command"}
            }),
        );
        tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                let ledger = bridge_providers::notifications::read_json(
                    &fixture
                        .service
                        .profile_root
                        .join("notification-delivery.json"),
                    json!({}),
                )
                .unwrap();
                if ledger
                    .as_object()
                    .is_some_and(|records| !records.is_empty())
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        crate::notifications::deliver_one(&fixture.service).await;
        let request = received.await.unwrap();
        assert!(
            request
                .to_ascii_lowercase()
                .contains("authorization: bearer private-notification-token"),
            "{request}"
        );
        assert!(request.contains("Codex 需要你的确认"));

        let ledger = bridge_providers::notifications::read_json(
            &fixture
                .service
                .profile_root
                .join("notification-delivery.json"),
            json!({}),
        )
        .unwrap();
        assert_eq!(ledger.as_object().unwrap().len(), 1);
        let record = ledger.as_object().unwrap().values().next().unwrap();
        assert_eq!(record["delivered"], true);
        assert!(record.get("body").is_none());
        assert!(record.get("token").is_none());
        assert!(!record.to_string().contains("private-notification-token"));
        crate::notifications::on_codex_event(
            fixture.service.clone(),
            thread,
            &json!({
                "method":"item/commandExecution/requestApproval",
                "id":"request-1",
                "params":{"threadId":thread,"turnId":"turn-1","itemId":"item-1","startedAtMs":1,"kind":"command"}
            }),
        );
        tokio::time::sleep(Duration::from_millis(30)).await;
        let deduplicated = bridge_providers::notifications::read_json(
            &fixture
                .service
                .profile_root
                .join("notification-delivery.json"),
            json!({}),
        )
        .unwrap();
        assert_eq!(deduplicated.as_object().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn mobile_update_routes_keep_authentication_and_identifier_bounds() {
        let fixture = api_fixture(None);
        let unauthenticated = router(fixture.service.clone())
            .oneshot(
                Request::builder()
                    .uri("/api/mobile/update?current=2.0.2")
                    .header(header::HOST, "127.0.0.1:18765")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(unauthenticated.status(), StatusCode::UNAUTHORIZED);

        let (status, value) = api_request(
            &fixture,
            Method::GET,
            "/api/mobile/update?current=../etc",
            Value::Null,
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(value["error"], "更新版本无效");

        let (status, _) = api_request(
            &fixture,
            Method::POST,
            "/api/mobile/update/prepare",
            json!({"version":"2.0.3","size":1}),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);

        let (status, _) = api_request(
            &fixture,
            Method::GET,
            "/api/mobile/update/status/not-an-id",
            Value::Null,
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        let (status, _) = api_request(
            &fixture,
            Method::GET,
            "/api/mobile/update/packages/not-an-id",
            Value::Null,
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn mobile_event_routes_preserve_cursor_and_scoped_read_contract() {
        let fixture = api_fixture(None);
        let unauthenticated = router(fixture.service.clone())
            .oneshot(
                Request::builder()
                    .uri("/api/mobile/events")
                    .header(header::HOST, "127.0.0.1:18765")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(unauthenticated.status(), StatusCode::UNAUTHORIZED);

        let stream_id = "event-stream";
        let thread = Uuid::new_v4().to_string();
        std::fs::write(
            fixture.service.profile_root.join("mobile-events.json"),
            json!({
                "streamId": stream_id,
                "cursor": 2,
                "events":[
                    {"id":"one","sequence":1,"host":"local","threadId":thread,"kind":"request","title":"Title","body":"Body","createdAt":1.0},
                    {"id":"two","sequence":2,"host":"desktop:claude","threadId":"other","kind":"completion","title":"Other","body":"Body","createdAt":1.0}
                ]
            })
            .to_string(),
        )
        .unwrap();
        let (status, value) = api_request(
            &fixture,
            Method::GET,
            "/api/mobile/events?after=0",
            Value::Null,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{value}");
        assert_eq!(value["cursor"], 2);
        assert_eq!(value["events"].as_array().unwrap().len(), 2);
        assert_eq!(value["events"][0]["clientId"], "codex");
        assert_eq!(value["events"][1]["provider"], "claude");
        assert_eq!(value["longPoll"], 60);

        let (status, snapshot) = api_request(
            &fixture,
            Method::POST,
            "/api/mobile/events/read",
            json!({
                "provider":"codex",
                "streamId":stream_id,
                "through":1,
                "host":"local",
                "threadId":thread
            }),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{snapshot}");
        let (status, value) = api_request(
            &fixture,
            Method::GET,
            "/api/mobile/events?after=0",
            Value::Null,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(value["unread"]["codex"], 0);
        assert_eq!(value["unread"]["claude"], 1);

        let (status, _) = api_request(
            &fixture,
            Method::POST,
            "/api/mobile/events/read",
            json!({"provider":"codex","streamId":"stale","through":2}),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn git_routes_require_login_and_stay_within_session_workspace() {
        if std::process::Command::new("git")
            .arg("--version")
            .output()
            .is_err()
        {
            return;
        }

        let fixture = api_fixture(None);
        let project = fixture._temp.path().join("project");
        initialize_git_project(&project);
        let thread = Uuid::new_v4();
        seed_git_session(&fixture, thread, &project);

        let unauthenticated = router(fixture.service.clone())
            .oneshot(
                Request::builder()
                    .uri(format!("/api/sessions/{thread}/git-status"))
                    .header(header::HOST, "127.0.0.1:18765")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(unauthenticated.status(), StatusCode::UNAUTHORIZED);

        let (status, value) = api_request(
            &fixture,
            Method::GET,
            &format!("/api/sessions/{thread}/git-status?section=all"),
            Value::Null,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(value["project"], "project");
        assert!(
            value["entries"]
                .as_array()
                .unwrap()
                .iter()
                .any(|entry| { entry["path"] == "tracked.txt" && entry["worktree"] == "M" })
        );
        assert!(
            value["entries"]
                .as_array()
                .unwrap()
                .iter()
                .any(|entry| { entry["path"] == "untracked.txt" && entry["untracked"] == true })
        );

        let (status, value) = api_request(
            &fixture,
            Method::GET,
            &format!("/api/sessions/{thread}/git-diff?path=tracked.txt&section=unstaged"),
            Value::Null,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert!(value["text"].as_str().unwrap().contains("-before"));
        assert!(value["text"].as_str().unwrap().contains("+after"));

        let (status, value) = api_request(
            &fixture,
            Method::GET,
            &format!("/api/sessions/{thread}/git-diff?path=../outside.txt&section=unstaged"),
            Value::Null,
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(value["error"].as_str().unwrap().contains("路径无效"));

        let missing_thread = Uuid::new_v4();
        let (status, _) = api_request(
            &fixture,
            Method::GET,
            &format!("/api/sessions/{missing_thread}/git-status"),
            Value::Null,
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn workbench_git_urls_use_the_same_project_and_reject_stale_pages() {
        let fixture = api_fixture(None);
        let project = fixture._temp.path().join("project");
        initialize_git_project(&project);
        let thread = Uuid::new_v4();
        seed_git_session(&fixture, thread, &project);
        let base = format!("/api/sessions/{thread}/workspace");
        let url = format!(
            "{base}/git-status?host=local&path=&limit=200&offset=0&collapseUntracked=true&section=all&view=1&includeBranches=true"
        );
        let (status, state) = api_request(&fixture, Method::GET, &url, Value::Null).await;
        assert_eq!(status, StatusCode::OK, "{state}");
        assert_eq!(state["readOnly"], true);
        let revision = state["commit"].as_str().unwrap();
        for query in [
            "git-diff?host=local&path=tracked.txt&section=unstaged&versioned=true".to_string(),
            "git-history?host=local&path=&limit=40&ref=all&view=1".to_string(),
            format!("git-commit?host=local&path=&revision={revision}&firstDiff=true"),
            format!("git-history-diff?host=local&path=tracked.txt&revision={revision}"),
            "git-branches?host=local&path=".to_string(),
        ] {
            let (status, value) = api_request(
                &fixture,
                Method::GET,
                &format!("{base}/{query}"),
                Value::Null,
            )
            .await;
            assert_eq!(status, StatusCode::OK, "{query}: {value}");
        }
        let version = state["version"].as_str().unwrap();
        std::fs::write(project.join("another.txt"), "another").unwrap();
        for suffix in [
            format!("version={version}"),
            "scope=host".into(),
            "cwd=other".into(),
        ] {
            let (status, _) = api_request(
                &fixture,
                Method::GET,
                &format!("{url}&{suffix}"),
                Value::Null,
            )
            .await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{suffix}");
        }
        let (status, _) = api_request(
            &fixture,
            Method::GET,
            &format!("{base}/git-status?host=remote"),
            Value::Null,
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn git_routes_reject_sessions_with_unavailable_cwd() {
        let fixture = api_fixture(None);
        let thread = Uuid::new_v4();
        let missing_cwd = fixture._temp.path().join("missing-project");
        seed_git_session(&fixture, thread, &missing_cwd);
        let (status, value) = api_request(
            &fixture,
            Method::GET,
            &format!("/api/sessions/{thread}/git-status"),
            Value::Null,
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert!(value["error"].as_str().unwrap().contains("工作区不可用"));
    }

    #[tokio::test]
    async fn account_quota_requires_login_local_scope_and_an_existing_owner() {
        let fixture = api_fixture(None);
        let path = "/api/account?cached=1";
        assert_eq!(
            raw_request(&fixture, Method::GET, path, &[], false).await.0,
            StatusCode::UNAUTHORIZED
        );
        for query in [
            "cached=true",
            "cached=1&cached=0",
            "id=other",
            "resetForecast=refresh",
        ] {
            let uri = format!("/api/account?{query}");
            assert_eq!(
                api_request(&fixture, Method::GET, &uri, Value::Null)
                    .await
                    .0,
                StatusCode::BAD_REQUEST
            );
        }
        for entry in ["ssh", "wsl:Debian", "codex:other"] {
            let uri = format!("{path}&entry={entry}");
            assert_eq!(
                api_request(&fixture, Method::GET, &uri, Value::Null)
                    .await
                    .0,
                StatusCode::NOT_IMPLEMENTED
            );
        }
        for uri in ["/api/account", path, "/api/account?entry=desktop&cached=0"] {
            let (status, headers, response) =
                api_request_with_headers(&fixture, Method::GET, uri, Value::Null).await;
            assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
            assert!(
                headers[header::CACHE_CONTROL]
                    .to_str()
                    .unwrap()
                    .contains("no-store")
            );
            assert_eq!(response.as_object().unwrap().len(), 1);
            assert!(response["error"].is_string());
        }
        assert_eq!(
            api_request(&fixture, Method::POST, path, json!({})).await.0,
            StatusCode::METHOD_NOT_ALLOWED
        );
        fixture
            .service
            .codex_enabled
            .store(false, std::sync::atomic::Ordering::Release);
        let (status, body) = api_request(&fixture, Method::GET, path, Value::Null).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert!(body["error"].as_str().unwrap().contains("未启用"));
        assert_eq!(fixture.fake.state.lock().unwrap().launches, 0);
        assert!(fixture.service.live_sessions.read().await.is_empty());
    }

    #[tokio::test]
    async fn account_details_reject_unscoped_writes_and_unverified_runtime() {
        let fixture = api_fixture(None);
        let id = format!("codex-readonly-{}", "a".repeat(64));
        let endpoint = "/api/accounts/details";
        for body in [
            json!({"id":"other", "section":"models"}),
            json!({"id":id,"section":"switch"}),
            json!({"id":id,"section":"models","path":"other"}),
            json!({"id":id,"section":"usage","refresh":"true"}),
        ] {
            assert_eq!(
                api_request(&fixture, Method::POST, endpoint, body).await.0,
                StatusCode::BAD_REQUEST
            );
        }
        let models = json!({"id":id,"section":"models"});
        assert_eq!(
            api_request(
                &fixture,
                Method::POST,
                "/api/accounts/details?entry=ssh",
                models.clone()
            )
            .await
            .0,
            StatusCode::NOT_IMPLEMENTED
        );
        assert_eq!(
            api_request(&fixture, Method::POST, endpoint, models)
                .await
                .0,
            StatusCode::SERVICE_UNAVAILABLE
        );
        assert_eq!(fixture.fake.state.lock().unwrap().launches, 0);
    }

    #[tokio::test]
    async fn accounts_route_is_read_only_and_rejects_unsupported_scope_or_forecast() {
        let fixture = api_fixture(None);
        let (status, value) = api_request(
            &fixture,
            Method::GET,
            "/api/accounts?entry=ssh",
            Value::Null,
        )
        .await;
        assert_eq!(status, StatusCode::NOT_IMPLEMENTED);
        assert!(value["error"].as_str().unwrap().contains("本机 Codex"));

        let (status, value) = api_request(
            &fixture,
            Method::GET,
            "/api/accounts?resetForecast=other",
            Value::Null,
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(value["error"].as_str().unwrap().contains("重置动态"));
        assert_eq!(
            api_request(
                &fixture,
                Method::GET,
                "/api/accounts?resetForecast=refresh",
                Value::Null
            )
            .await
            .0,
            StatusCode::SERVICE_UNAVAILABLE
        );
        assert_eq!(fixture.fake.state.lock().unwrap().launches, 0);

        let (status, value) = api_request(
            &fixture,
            Method::POST,
            "/api/accounts",
            json!({"action":"switch","id":"credential-like"}),
        )
        .await;
        assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED);
        assert!(value.is_null() || value["error"].is_string());

        let (status, value) = api_request(
            &fixture,
            Method::GET,
            "/api/accounts?apiKey=credential-like",
            Value::Null,
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(value.is_null() || value["error"].is_string());
    }

    #[tokio::test]
    async fn session_transfer_usage_counts_authenticated_response_body_bytes() {
        let fixture = api_fixture(None);
        let thread = Uuid::from_u128(0x76543210);
        seed_codex_history(&fixture, thread);
        let response = router(fixture.service.clone())
            .oneshot(
                Request::builder()
                    .uri(format!("/api/sessions/{thread}"))
                    .header("host", "127.0.0.1:18765")
                    .header("cookie", &fixture.cookie)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let bytes = to_bytes(response.into_body(), 2 * 1024 * 1024)
            .await
            .unwrap();
        assert!(!bytes.is_empty());

        let (status, usage) =
            api_request(&fixture, Method::GET, "/api/session-transfers", Value::Null).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(usage["totalBytes"], bytes.len() as u64);
        assert_eq!(usage["totalReusedBytes"], 0);
        assert_eq!(usage["sessions"][0]["provider"], "codex");
        assert_eq!(usage["sessions"][0]["host"], "local");
        assert_eq!(usage["sessions"][0]["sessionId"], thread.to_string());
        assert_eq!(usage["sessions"][0]["title"], "fixture");
        let mut headers = HeaderMap::new();
        headers.insert("cookie", fixture.cookie.parse().unwrap());
        let owner = fixture.service.auth.session_owner(&headers).unwrap();
        assert_eq!(
            fixture
                .service
                .auth
                .manage(AuthDevicesCommand::Usage { id: owner.clone() })
                .unwrap(),
            usage
        );

        let (status, repeated) =
            api_request(&fixture, Method::GET, "/api/session-transfers", Value::Null).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(repeated, usage);

        let unauthenticated = router(fixture.service.clone())
            .oneshot(
                Request::builder()
                    .uri("/api/session-transfers")
                    .header("host", "127.0.0.1:18765")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(unauthenticated.status(), StatusCode::UNAUTHORIZED);

        fixture.service.auth.logout(&headers).unwrap();
        assert_eq!(
            fixture.transfer_usage.summary(&owner).unwrap(),
            json!({"totalBytes":0,"totalReusedBytes":0,"sessions":[]})
        );
    }

    #[tokio::test]
    async fn session_diagnostics_requires_login_and_rejects_invalid_queries_and_methods() {
        let fixture = api_fixture(None);
        let response = router(fixture.service.clone())
            .oneshot(
                Request::builder()
                    .uri("/api/sessions/diagnostics")
                    .header("host", "127.0.0.1:18765")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);

        for uri in [
            "/api/sessions/diagnostics?thread=not-a-uuid",
            "/api/sessions/diagnostics?thread=00000000-0000-4000-8000-000000000001&extra=1",
            "/api/sessions/diagnostics?other=1",
        ] {
            let (status, _) = api_request(&fixture, Method::GET, uri, Value::Null).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{uri}");
        }

        let (status, _) = api_request(
            &fixture,
            Method::POST,
            "/api/sessions/diagnostics",
            json!({}),
        )
        .await;
        assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED);
    }

    #[tokio::test]
    async fn session_diagnostics_aggregates_hosts_with_bounded_concurrency_and_redaction() {
        let fixture = api_fixture_with_remote(None);
        let thread = Uuid::from_u128(0x12345678);
        seed_diagnostics_local(&fixture, thread);
        let hosts = (0..6)
            .map(|index| {
                json!({
                    "hostId": format!("secret-host-id-{index:02}"),
                    "alias": format!("secret-ssh-alias-{index:02}"),
                    "displayName": format!("secret-display-name-{index:02}")
                })
            })
            .collect::<Vec<_>>();
        seed_managed_ssh_hosts(&fixture, json!(hosts));

        let remote = fixture.remote.as_ref().unwrap();
        remote
            .library
            .diagnostics_delay_ms
            .store(25, Ordering::SeqCst);
        remote
            .diagnostics_unavailable_aliases
            .lock()
            .unwrap()
            .insert("secret-ssh-alias-01".into());
        remote
            .diagnostics_store_unavailable_aliases
            .lock()
            .unwrap()
            .insert("secret-ssh-alias-02".into());

        let (status, headers, report) = api_request_with_headers(
            &fixture,
            Method::GET,
            &format!("/api/sessions/diagnostics?thread={thread}"),
            Value::Null,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{report}");
        assert_eq!(
            headers[header::CONTENT_DISPOSITION],
            "attachment; filename=\"codex-session-diagnostics.json\""
        );
        assert_eq!(report["schemaVersion"], 1);
        assert!(report["generatedAt"].as_u64().is_some());
        assert_eq!(report["remoteHostCount"], 6);

        let rows = report["hosts"].as_array().unwrap();
        assert_eq!(rows.len(), 7);
        assert_eq!(rows[0]["host"], "local");
        for (index, row) in rows.iter().enumerate().skip(1) {
            assert_eq!(row["host"], format!("remote-{index}"));
        }
        assert_eq!(rows[0]["status"], "ok");
        assert_eq!(rows[0]["phase"], "discovery");
        assert_eq!(rows[0]["counts"]["cli"], 1);
        assert_eq!(rows[0]["target"]["found"], true);
        assert_eq!(rows[0]["target"]["reason"], "rollout_missing");
        assert_eq!(rows[2]["status"], "unavailable");
        assert_eq!(rows[2]["phase"], "ssh");
        assert_eq!(rows[2]["reason"], "remote_read_failed");
        assert_eq!(rows[3]["status"], "unavailable");
        assert_eq!(rows[3]["phase"], "store");
        assert_eq!(rows[3]["reason"], "store_read_failed");
        assert!(rows[1]["counts"]["cli"].as_u64().is_some());
        assert_eq!(rows[4]["status"], "ok");
        assert_eq!(rows[5]["status"], "ok");
        assert_eq!(rows[6]["status"], "ok");

        let serialized = report.to_string();
        assert!(!serialized.contains("secret-"));
        assert!(!serialized.contains(&thread.to_string()));
        assert!(!serialized.contains(&fixture._temp.path().to_string_lossy().to_string()));
        assert!(rows.iter().all(|row| {
            row["host"] == "local"
                || row["host"]
                    .as_str()
                    .is_some_and(|label| label.starts_with("remote-"))
        }));

        let diagnostics_threads = remote.library.diagnostics_threads.lock().unwrap();
        assert_eq!(diagnostics_threads.len(), 6);
        assert!(
            diagnostics_threads
                .iter()
                .all(|observed| *observed == Some(thread))
        );
        assert_eq!(remote.library.diagnostics_peak.load(Ordering::SeqCst), 4);
    }

    #[tokio::test]
    async fn session_diagnostics_keeps_local_store_failure_in_the_aggregate() {
        let fixture = api_fixture(None);
        let (status, report) = api_request(
            &fixture,
            Method::GET,
            "/api/sessions/diagnostics",
            Value::Null,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{report}");
        assert_eq!(report["remoteHostCount"], 0);
        assert_eq!(report["hosts"].as_array().unwrap().len(), 1);
        assert_eq!(report["hosts"][0]["host"], "local");
        assert_eq!(report["hosts"][0]["status"], "unavailable");
        assert_eq!(report["hosts"][0]["phase"], "store");
        assert_eq!(report["hosts"][0]["reason"], "store_read_failed");
    }

    #[tokio::test]
    async fn session_diagnostics_fails_when_remote_host_registry_cannot_be_read() {
        let fixture = api_fixture(None);
        let database = fixture
            .service
            .profile
            .codex_home
            .join(".codex-global-state.sqlite");
        std::fs::write(database, b"not a sqlite database").unwrap();

        let (status, report) = api_request(
            &fixture,
            Method::GET,
            "/api/sessions/diagnostics",
            Value::Null,
        )
        .await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert!(report.get("hosts").is_none());
    }

    async fn register_local_directory(fixture: &ApiFixture, path: &Path) -> String {
        let (status, value) = api_request(
            fixture,
            Method::POST,
            "/api/projects",
            json!({"path":path,"createDirectory":false,"host":"local"}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{value}");
        assert_eq!(value["project"]["nativeProject"], false);
        value["project"]["key"].as_str().unwrap().to_owned()
    }

    #[test]
    fn approval_request_keeps_json_rpc_id_type_and_rejects_extra_fields() {
        for request_id in [json!(7), json!("7")] {
            let request = serde_json::from_value::<RespondRequest>(json!({
                "requestId":request_id,
                "response":{"decision":"accept"}
            }))
            .unwrap();
            assert_eq!(request.request_id, request_id);
        }
        let question_request = serde_json::from_value::<RespondRequest>(json!({
            "requestId":9,
            "response":{"answers":{"layout":["窄屏","宽屏"]}}
        }))
        .unwrap();
        assert!(matches!(
            question_request.response,
            ApprovalResponseInput::Answers(ApprovalAnswers { answers })
                if answers.get("layout") == Some(&vec!["窄屏".to_owned(), "宽屏".to_owned()])
        ));
        let async_answer = serde_json::from_value::<RespondRequest>(json!({
            "requestId":"async:turn:item",
            "response":{"answers":{"[\"request_user_input_async\",\"item\",0]":["Yes"]}}
        }))
        .unwrap();
        assert!(matches!(
            async_answer.response,
            ApprovalResponseInput::Answers(ApprovalAnswers { answers })
                if answers.get("[\"request_user_input_async\",\"item\",0]") == Some(&vec!["Yes".to_owned()])
        ));
        let async_skip = serde_json::from_value::<RespondRequest>(json!({
            "requestId":"async:turn:item",
            "response":{"action":"skip","questionId":"question"}
        }))
        .unwrap();
        assert!(matches!(
            async_skip.response,
            ApprovalResponseInput::AsyncQuestionSkip(AsyncQuestionSkip { action, question_id })
                if action == "skip" && question_id == "question"
        ));
        assert!(
            serde_json::from_value::<RespondRequest>(json!({
                "requestId":7,
                "response":{"decision":"accept"},
                "threadId":"another-thread"
            }))
            .is_err()
        );
        assert!(
            serde_json::from_value::<RespondRequest>(json!({
                "requestId":7,
                "response":{"decision":"accept","requestId":8}
            }))
            .is_err()
        );
        assert!(
            serde_json::from_value::<RespondRequest>(json!({
                "requestId":7,
                "response":{"decision":"accept","permissions":{"network":{"enabled":true}}}
            }))
            .is_err()
        );
        assert!(
            serde_json::from_value::<RespondRequest>(json!({
                "requestId":7,
                "response":{"decision":"accept","scope":"session"}
            }))
            .is_err()
        );
        assert!(
            serde_json::from_value::<RespondRequest>(json!({
                "requestId":7,
                "response":{"decision":"accept","answers":{"layout":["x"]}}
            }))
            .is_err()
        );
        assert!(
            serde_json::from_value::<RespondRequest>(json!({
                "requestId":7,
                "response":{"answers":{"layout":["x"]},"other":true}
            }))
            .is_err()
        );
        assert!(
            serde_json::from_value::<RespondRequest>(json!({
                "requestId":"async:turn:item",
                "response":{"action":"skip","questionId":"question","answers":{}}
            }))
            .is_err()
        );
    }

    #[tokio::test]
    async fn async_question_response_requires_a_local_join_and_never_restores_a_thread() {
        let mut fixture = api_fixture(None);
        let thread = Uuid::new_v4();
        seed_codex_history(&fixture, thread);
        let route = format!("/api/sessions/{thread}/respond");
        let path = format!("{route}?host=local");
        for (login, expected) in [
            (false, StatusCode::UNAUTHORIZED),
            (true, StatusCode::FORBIDDEN),
        ] {
            let (status, _, _) = raw_request(
                &fixture,
                Method::POST,
                &path,
                &[("origin", "http://127.0.0.1:18765")],
                login,
            )
            .await;
            assert_eq!(status, expected);
        }
        for response in [
            json!({"action":"skip","questionId":"one"}),
            json!({"answers":{"one":["Alpha"]}}),
        ] {
            let body = json!({"requestId":"async:turn:item", "response":response});
            let remote = format!("{route}?host=ssh");
            assert_eq!(
                api_request(&fixture, Method::POST, &remote, body.clone())
                    .await
                    .0,
                StatusCode::BAD_REQUEST
            );
            assert_eq!(
                api_request(&fixture, Method::POST, &path, body.clone())
                    .await
                    .0,
                StatusCode::CONFLICT
            );
            Arc::get_mut(&mut fixture.service).unwrap().local_management = false;
            assert_eq!(
                api_request(&fixture, Method::POST, &path, body).await.0,
                StatusCode::FORBIDDEN
            );
            Arc::get_mut(&mut fixture.service).unwrap().local_management = true;
        }
        assert!(fixture.service.live_sessions.read().await.is_empty());
    }

    #[test]
    fn async_question_skip_filters_only_selected_questions_and_never_native_approvals() {
        let request = json!({
            "id":"async:turn:item",
            "method":"bridge/requestUserInputAsync",
            "supported":true,
            "params":{"questions":[{"id":"one"},{"id":"two"}]}
        });
        let visible =
            visible_async_question_request(request.clone(), &HashSet::from(["one".to_owned()]))
                .unwrap();
        assert_eq!(visible["params"]["questions"], json!([{"id":"two"}]));
        assert_eq!(request["params"]["questions"].as_array().unwrap().len(), 2);
        assert!(
            visible_async_question_request(
                request,
                &HashSet::from(["one".to_owned(), "two".to_owned()])
            )
            .is_none()
        );
        assert!(visible_async_question_request(
            json!({"id":"native","method":"item/tool/requestUserInput","params":{"questions":[{"id":"one"}]}}),
            &HashSet::from(["one".to_owned()])
        )
        .is_none());
    }

    #[test]
    fn stop_request_requires_an_explicit_turn_and_rejects_extra_fields() {
        assert!(serde_json::from_value::<StopRequest>(json!({})).is_err());
        assert!(
            serde_json::from_value::<StopRequest>(json!({
                "expectedTurnId":"turn-current",
                "turnId":"turn-other"
            }))
            .is_err()
        );
        assert_eq!(
            serde_json::from_value::<StopRequest>(json!({"expectedTurnId":"turn-current"}))
                .unwrap()
                .expected_turn_id,
            "turn-current"
        );
    }

    #[test]
    fn stop_turn_ids_reject_empty_whitespace_controls_and_oversized_values() {
        assert!(!valid_codex_turn_id(""));
        assert!(!valid_codex_turn_id(" \t"));
        assert!(!valid_codex_turn_id("turn\nother"));
        assert!(!valid_codex_turn_id(&"x".repeat(257)));
        assert!(valid_codex_turn_id("turn-current"));
    }

    #[test]
    fn stop_receipt_is_stable_per_thread_and_native_turn() {
        let thread = Uuid::new_v4();
        let first = stop_receipt_id(thread, "turn-current");
        assert_eq!(first, stop_receipt_id(thread, "turn-current"));
        assert_ne!(first, stop_receipt_id(thread, "turn-next"));
        assert_ne!(first, stop_receipt_id(Uuid::new_v4(), "turn-current"));
    }

    fn seed_created_index(fixture: &ApiFixture, path: &Path, thread_source: Option<&str>) {
        let home = &fixture.service.profile.codex_home;
        let db = rusqlite::Connection::open(home.join("state_creation.sqlite")).unwrap();
        db.execute_batch(
            "CREATE TABLE threads (id TEXT PRIMARY KEY,cwd TEXT,archived INTEGER,
            rollout_path TEXT,updated_at INTEGER,title TEXT,source TEXT,originator TEXT,
            thread_source TEXT,model_provider TEXT);",
        )
        .unwrap();
        let thread_id = fixture.fake.state.lock().unwrap().thread_id;
        db.execute(
            "INSERT INTO threads VALUES (?1,?2,0,'fixture.jsonl',1,'','vscode',
                   'codex-mobile-bridge-rust',?3,'magpie')",
            rusqlite::params![thread_id.to_string(), path.to_str().unwrap(), thread_source],
        )
        .unwrap();
    }

    #[tokio::test]
    async fn cli_creation_checks_the_index_and_only_repeats_verification() {
        let fixture = api_fixture(None);
        let project = fixture._temp.path().join("cli-only");
        std::fs::create_dir(&project).unwrap();
        let (status, registered) = api_request(
            &fixture,
            Method::POST,
            "/api/projects",
            json!({"host":"local","path":project,"kind":"cli"}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{registered}");
        let key = &registered["project"]["key"];
        let list = "/api/projects?kind=cli";
        let (_, projects) = api_request(&fixture, Method::GET, list, Value::Null).await;
        assert_eq!(projects["projects"], json!([registered["project"]]));
        assert!(fixture.service.project_registry.list().unwrap().is_empty());
        assert_eq!(fixture.fake.state.lock().unwrap().launches, 0);
        let id = Uuid::new_v4();
        let submit = |kind| {
            api_request(
                &fixture,
                Method::POST,
                "/api/sessions",
                json!({"id":id,"project":key,"title":"","kind":kind}),
            )
        };
        assert_eq!(submit("desktop").await.0, StatusCode::BAD_REQUEST);
        assert_eq!(submit("cli").await.0, StatusCode::CONFLICT);
        seed_created_index(&fixture, &project, Some("cli"));
        let (status, result) = submit("cli").await;
        assert_eq!(status, StatusCode::OK, "{result}");
        assert_eq!(result["opened"], false);
        assert_eq!(submit("cli").await.1, result);
        let (_, projects) = api_request(&fixture, Method::GET, list, Value::Null).await;
        assert_eq!(projects["projects"].as_array().unwrap().len(), 1);
        std::fs::rename(&project, fixture._temp.path().join("moved")).unwrap();
        std::fs::create_dir(&project).unwrap();
        assert_eq!(submit("cli").await.0, StatusCode::CONFLICT);
        let state = fixture.fake.state.lock().unwrap();
        assert_eq!(state.opens, 0);
        assert_eq!(state.methods[0].1["threadSource"], "cli");
        assert!(state.methods[0].1.get("projectId").is_none());
        assert_eq!(
            state
                .methods
                .iter()
                .map(|(method, _)| method.as_str())
                .collect::<Vec<_>>(),
            [
                "thread/start",
                "thread/read",
                "thread/section/move",
                "thread/read",
                "thread/turns/list",
                "thread/read",
                "thread/turns/list"
            ]
        );
    }

    #[tokio::test]
    async fn cli_project_discovery_uses_only_known_cli_origins_and_rechecks_kind() {
        let fixture = api_fixture(None);
        let home = &fixture.service.profile.codex_home;
        seed_created_index(&fixture, home, Some("cli"));
        let db = rusqlite::Connection::open(home.join("state_creation.sqlite")).unwrap();
        for (origin, source, kind) in [
            ("codex-mobile-bridge-rust", "vscode", None),
            ("codex-mobile-bridge-rust", "vscode", Some("subagent")),
            ("codex-mobile-bridge-rust", "other", Some("cli")),
            ("codex-mobile-bridge-rust-other", "vscode", Some("cli")),
            ("codex_vscode", "vscode", Some("cli")),
        ] {
            let path = fixture._temp.path().join(Uuid::new_v4().to_string());
            std::fs::create_dir(&path).unwrap();
            db.execute(
                "INSERT INTO threads VALUES (?1,?2,0,'',1,'',?3,?4,?5,'magpie')",
                rusqlite::params![
                    Uuid::new_v4().to_string(),
                    path.to_str().unwrap(),
                    source,
                    origin,
                    kind
                ],
            )
            .unwrap();
        }
        let list = "/api/projects?kind=cli";
        let (_, projects) = api_request(&fixture, Method::GET, list, Value::Null).await;
        let rows = projects["projects"].as_array().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(
            rows[0]["cwd"],
            inspect_selected_local_project(home.to_str().unwrap())
                .unwrap()
                .canonical_path
        );
        db.execute(
            "UPDATE threads SET thread_source=NULL WHERE cwd=?1",
            [home.to_str().unwrap()],
        )
        .unwrap();
        let (status, _) = api_request(
            &fixture,
            Method::POST,
            "/api/sessions",
            json!({"id":Uuid::new_v4(),"title":"","kind":"cli","project":rows[0]["key"]}),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(fixture.fake.state.lock().unwrap().launches, 0);
    }

    #[tokio::test]
    async fn creation_models_bind_native_project_and_preserve_request_identity() {
        let fixture = api_fixture(None);
        fixture.fake.state.lock().unwrap().supports_creation_models = true;
        let project = fixture._temp.path().join("selected-project");
        add_trusted_native_project(&fixture, &project);
        seed_created_index(&fixture, &project, None);
        let (_, projects) = api_request(&fixture, Method::GET, "/api/projects", Value::Null).await;
        assert_eq!(projects["createModels"], true);
        let key = projects["projects"][0]["key"].as_str().unwrap();
        let url =
            format!("/api/projects/models?entry=desktop&kind=desktop&project={key}&refresh=true");
        let (status, catalog) = api_request(&fixture, Method::GET, &url, Value::Null).await;
        assert_eq!(status, StatusCode::OK);
        let mut body = json!({"id":Uuid::new_v4(), "project":key,"kind":"desktop", "title":"Project",
            "model":catalog["models"][0]["id"],"effort":"high","modelCatalogIdentity":"verified-local|independent"});
        let submit = |body| api_request(&fixture, Method::POST, "/api/sessions", body);
        assert_eq!(submit(body.clone()).await.0, StatusCode::CONFLICT);
        body["modelCatalogIdentity"] = catalog["cache"]["identity"].clone();
        body["effort"] = json!("max");
        assert_eq!(submit(body.clone()).await.0, StatusCode::CONFLICT);
        body["effort"] = json!("high");
        let (status, first) = submit(body.clone()).await;
        assert_eq!(status, StatusCode::OK, "{first}");
        body["modelCatalogIdentity"] = json!("refreshed");
        assert_eq!(submit(body.clone()).await.1["id"], first["id"]);
        body["model"] = json!("different");
        assert_eq!(submit(body).await.0, StatusCode::CONFLICT);
        let state = fixture.fake.state.lock().unwrap();
        let starts = state
            .methods
            .iter()
            .filter(|(method, _)| method == "thread/start")
            .collect::<Vec<_>>();
        assert_eq!(starts.len(), 1);
        assert_eq!(starts[0].1["model"], catalog["models"][0]["id"]);
        assert_eq!(
            starts[0].1["config"],
            json!({"model_reasoning_effort":"high"})
        );
        assert_eq!(starts[0].1["projectId"], "native-project-id");
        assert!(
            !state
                .methods
                .iter()
                .any(|(method, _)| method == "turn/start")
        );
    }

    #[tokio::test]
    async fn creation_models_quarantine_a_mismatching_native_receipt_before_metadata() {
        let fixture = api_fixture(Some("different-model"));
        fixture.fake.state.lock().unwrap().supports_creation_models = true;
        let url = "/api/projects/models?kind=desktop&project=local%7Cindependent";
        let (status, catalog) = api_request(&fixture, Method::GET, url, Value::Null).await;
        assert_eq!(status, StatusCode::OK);
        let mut body = json!({"id":Uuid::new_v4(), "project":"local|independent", "title":"Never written",
            "model":catalog["currentModel"],"effort":"high","modelCatalogIdentity":catalog["cache"]["identity"]});
        for _ in 0..2 {
            assert_eq!(
                api_request(&fixture, Method::POST, "/api/sessions", body.clone())
                    .await
                    .0,
                StatusCode::CONFLICT
            );
            body["modelCatalogIdentity"] = json!("refreshed");
        }
        let state = fixture.fake.state.lock().unwrap();
        assert_eq!(state.methods.len(), 1);
        assert_eq!(state.methods[0].0, "thread/start");
        assert_eq!(state.opens, 0);
        assert_eq!(state.launches, state.closes);
    }

    #[tokio::test]
    async fn projects_advertise_only_independent_local_creation() {
        let fixture = api_fixture(None);
        let (status, value) =
            api_request(&fixture, Method::GET, "/api/projects", Value::Null).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(value["canBrowse"], true);
        assert_eq!(value["createModels"], false);
        assert_eq!(value["projects"], json!([]));
        assert_eq!(value["environments"][0]["key"], "desktop|local");
    }

    #[tokio::test]
    async fn local_catalog_routes_models_and_skills_without_remote_fallback() {
        let fixture = api_fixture(None);
        let thread = Uuid::new_v4();
        let (status, catalog) = api_request(
            &fixture,
            Method::GET,
            &format!("/api/sessions/{thread}/catalog?kind=models&host=local&refresh=true"),
            Value::Null,
        )
        .await;

        assert_eq!(status, StatusCode::OK, "{catalog}");
        assert_eq!(catalog["kind"], "models");
        assert_eq!(catalog["modelSource"], "magpie");
        assert_eq!(catalog["models"][0]["id"], "xmy:日卡/deepseek-v4.1-flash");
        assert_eq!(catalog["currentModel"], "xmy:日卡/deepseek-v4.1-flash");
        assert_eq!(catalog["fastMode"]["allowed"], false);
        assert_eq!(*fixture.catalog.calls.lock().unwrap(), vec![thread]);

        let (skills_status, skills) = api_request(
            &fixture,
            Method::GET,
            &format!(
                "/api/sessions/{thread}/catalog?kind=skills&q=Fixture&limit=1&offset=2&refresh=true&id=skill-id&id=other-id"
            ),
            Value::Null,
        )
        .await;
        assert_eq!(skills_status, StatusCode::OK, "{skills}");
        assert_eq!(skills["kind"], "skills");
        assert_eq!(skills["skills"][0]["id"], "skill-id");
        assert_eq!(skills["skills"][0]["displayName"], "Fixture Skill");
        assert_eq!(skills["selectedSkills"][0]["id"], "skill-id");
        assert_eq!(skills["cache"]["state"], "fresh");
        assert_eq!(*fixture.catalog.calls.lock().unwrap(), vec![thread]);
        assert_eq!(
            *fixture.catalog.skill_calls.lock().unwrap(),
            vec![(
                thread,
                "Fixture".into(),
                2,
                1,
                vec!["skill-id".into(), "other-id".into()],
                true
            )]
        );

        let (remote_status, _) = api_request(
            &fixture,
            Method::GET,
            &format!("/api/sessions/{thread}/catalog?kind=skills&host=ssh%3Afixture"),
            Value::Null,
        )
        .await;
        assert_eq!(remote_status, StatusCode::BAD_REQUEST);
        assert_eq!(*fixture.catalog.calls.lock().unwrap(), vec![thread]);
        assert_eq!(fixture.catalog.skill_calls.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn model_catalog_failure_is_visible_and_never_falls_back() {
        let fixture = api_fixture(None);
        fixture.catalog.unavailable.store(true, Ordering::Release);
        let thread = Uuid::new_v4();
        let (status, value) = api_request(
            &fixture,
            Method::GET,
            &format!("/api/sessions/{thread}/catalog?kind=models"),
            Value::Null,
        )
        .await;

        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert!(
            value["error"]
                .as_str()
                .unwrap()
                .contains("不会切换模型提供方")
        );
        assert_eq!(*fixture.catalog.calls.lock().unwrap(), vec![thread]);
    }

    #[tokio::test]
    async fn model_catalog_route_requires_authentication_before_reading() {
        let fixture = api_fixture(None);
        let thread = Uuid::new_v4();
        let response = router(fixture.service.clone())
            .oneshot(
                Request::builder()
                    .uri(format!("/api/sessions/{thread}/catalog?kind=models"))
                    .header("host", "127.0.0.1:18765")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        assert!(fixture.catalog.calls.lock().unwrap().is_empty());
        assert!(fixture.catalog.skill_calls.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn model_settings_require_a_resumed_local_session_and_strict_input() {
        let fixture = api_fixture(None);
        let thread = Uuid::new_v4();
        let (status, value) = api_request(
            &fixture,
            Method::POST,
            &format!("/api/sessions/{thread}/settings?host=local"),
            json!({"model":"xmy:日卡/deepseek-v4.1-flash","effort":"high"}),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(value["code"], "session_not_resumed");
        assert!(value["error"].as_str().unwrap().contains("设置未发送"));

        let (remote_status, _) = api_request(
            &fixture,
            Method::POST,
            &format!("/api/sessions/{thread}/settings?host=ssh%3Afixture"),
            json!({"model":"model"}),
        )
        .await;
        assert_eq!(remote_status, StatusCode::BAD_REQUEST);

        let (extra_status, _) = api_request(
            &fixture,
            Method::POST,
            &format!("/api/sessions/{thread}/settings"),
            json!({"model":"model","provider":"magpie"}),
        )
        .await;
        assert_eq!(extra_status, StatusCode::UNPROCESSABLE_ENTITY);
    }

    #[tokio::test]
    async fn model_settings_require_csrf_before_session_lookup() {
        let fixture = api_fixture(None);
        let thread = Uuid::new_v4();
        let response = router(fixture.service.clone())
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri(format!("/api/sessions/{thread}/settings"))
                    .header("host", "127.0.0.1:18765")
                    .header("origin", "http://127.0.0.1:18765")
                    .header("cookie", &fixture.cookie)
                    .header("content-type", "application/json")
                    .body(Body::from(json!({"model":"model"}).to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::FORBIDDEN);
        assert!(fixture.service.live_sessions.read().await.is_empty());
    }

    #[tokio::test]
    async fn project_discovery_failure_preserves_independent_chat_creation() {
        let fixture = api_fixture(Some("project/list"));
        let (status, value) =
            api_request(&fixture, Method::GET, "/api/projects", Value::Null).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(value["projects"], json!([]));
        assert!(value["projectWarning"].as_str().is_some());

        let (create_status, _) = api_request(
            &fixture,
            Method::POST,
            "/api/sessions",
            json!({"id":Uuid::new_v4(),"project":"local|independent","title":""}),
        )
        .await;
        assert_eq!(create_status, StatusCode::OK);
    }

    #[tokio::test]
    async fn remote_cli_project_query_returns_an_explicit_unsupported_response() {
        let fixture = api_fixture(None);
        let (status, value) = api_request(
            &fixture,
            Method::GET,
            "/api/projects?host=ssh%3Aexample",
            Value::Null,
        )
        .await;
        assert_eq!(status, StatusCode::NOT_IMPLEMENTED);
        assert!(value["error"].as_str().unwrap().contains("远程 CLI"));
        assert_eq!(fixture.fake.state.lock().unwrap().launches, 0);
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn linux_reconnect_is_explicit_and_requires_a_verified_owner() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        use std::os::unix::net::UnixListener;

        let fixture = api_fixture(None);
        let thread = Uuid::new_v4();
        seed_codex_history(&fixture, thread);
        let service = &fixture.service;
        let home = &service.profile.codex_home;
        let control = home.join("app-server-control");
        std::fs::create_dir(&control).unwrap();
        let socket = control.join("app-server-control.sock");
        std::fs::write(&socket, b"not a socket").unwrap();
        assert!(!resume_available(service, Source::Cli));
        std::fs::remove_file(&socket).unwrap();
        // The real control link may point to a shorter socket path (sun_path is bounded).
        let temp = tempfile::tempdir_in("/tmp").unwrap();
        let target = temp.path().join("owner.sock");
        let listener = UnixListener::bind(&target).unwrap();
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o600)).unwrap();
        symlink(target, socket).unwrap();
        listener.set_nonblocking(true).unwrap();
        assert!(resume_available(service, Source::Ide));
        assert!(!resume_available(service, Source::Desktop));

        let route = format!("/api/sessions/{thread}");
        let (status, page) = api_request(
            &fixture,
            Method::GET,
            &format!("{route}/timeline?limit=1"),
            Value::Null,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(page["meta"]["access"]["canReconnect"], true);
        assert_eq!(page["meta"]["access"]["canSend"], false);
        assert_eq!(
            listener.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );

        let bin = home.join("packages/app-server-daemon/current/bin");
        std::fs::create_dir_all(&bin).unwrap();
        symlink("/bin/false", bin.join("codex")).unwrap();
        let (status, _) = api_request(
            &fixture,
            Method::POST,
            &format!("{route}/reconnect"),
            json!({"activate":true}),
        )
        .await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert!(service.live_sessions.read().await.is_empty());
    }

    #[tokio::test]
    async fn timeline_uses_opaque_rollout_cursors_and_reads_long_message_details() {
        let fixture = api_fixture(None);
        let thread = Uuid::new_v4();
        seed_codex_history(&fixture, thread);

        let (status, newest) = api_request(
            &fixture,
            Method::GET,
            &format!("/api/sessions/{thread}/timeline?limit=2"),
            Value::Null,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{newest}");
        assert_eq!(newest["rows"].as_array().unwrap().len(), 2);
        assert_eq!(newest["rows"][0]["id"], "user-4");
        assert!(newest["hasMore"].as_bool().unwrap());
        assert_eq!(newest["meta"]["historyComplete"], false);
        assert!(newest["before"].as_str().unwrap().starts_with("v1."));

        let before = newest["before"].as_str().unwrap();
        let (older_status, older) = api_request(
            &fixture,
            Method::GET,
            &format!("/api/sessions/{thread}/timeline?limit=2&before={before}"),
            Value::Null,
        )
        .await;
        assert_eq!(older_status, StatusCode::OK, "{older}");
        assert_eq!(older["rows"][0]["id"], "user-3");
        assert_eq!(older["reset"], false);

        let long_row = &newest["rows"][1];
        assert_eq!(long_row["id"], "assistant-4");
        assert_eq!(long_row["truncated"], true);
        let (detail_status, detail) = api_request(
            &fixture,
            Method::GET,
            &format!(
                "/api/sessions/{thread}/detail?key={}&version={}&offset=0",
                long_row["detailCursor"].as_str().unwrap(),
                long_row["version"].as_str().unwrap()
            ),
            Value::Null,
        )
        .await;
        assert_eq!(detail_status, StatusCode::OK, "{detail}");
        assert_eq!(detail["key"], long_row["key"]);
        assert_eq!(detail["offset"], 0);
        assert!(detail["text"].as_str().unwrap().starts_with("answer-4"));
        assert!(detail["next"].as_u64().is_some());
        assert_eq!(fixture.fake.state.lock().unwrap().launches, 0);
    }

    fn add_trusted_native_project(fixture: &ApiFixture, path: &Path) -> String {
        std::fs::create_dir_all(path).unwrap();
        fixture.fake.state.lock().unwrap().projects = vec![json!({
            "id":"native-project-id",
            "name":"Trusted workspace",
            "roots":[{"path":path}]
        })];
        path.to_str().unwrap().to_owned()
    }

    #[tokio::test]
    async fn lists_only_trusted_native_app_server_projects_with_bound_directory_identity() {
        let fixture = api_fixture(None);
        let directory = fixture._temp.path().join("trusted-workspace");
        add_trusted_native_project(&fixture, &directory);

        let (status, value) = api_request(
            &fixture,
            Method::GET,
            "/api/projects?entry=desktop",
            Value::Null,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(value["canBrowse"], true);
        assert_eq!(value["projects"].as_array().unwrap().len(), 1);
        let project = &value["projects"][0];
        assert_eq!(project["host"], "local");
        assert_eq!(project["type"], "desktop");
        assert_eq!(project["nativeProject"], true);
        assert_eq!(
            project["cwd"],
            bridge_platform::inspect_local_directory(&directory)
                .unwrap()
                .canonical_path
        );
        assert!(
            project["key"]
                .as_str()
                .unwrap()
                .starts_with("local|app-server:")
        );
        let methods = fixture.fake.state.lock().unwrap().methods.clone();
        assert_eq!(
            methods
                .iter()
                .filter(|(method, _)| method == "project/list")
                .count(),
            1
        );
        assert_eq!(
            methods
                .iter()
                .filter(|(method, _)| method == "config/read")
                .count(),
            1
        );
        assert!(methods.iter().all(|(method, _)| method != "thread/start"));
    }

    #[tokio::test]
    async fn uuid_native_project_key_remains_trustable_and_creatable() {
        let fixture = api_fixture(None);
        let directory = fixture._temp.path().join("uuid-native-workspace");
        std::fs::create_dir(&directory).unwrap();
        let native_id = Uuid::new_v4().to_string();
        fixture.fake.state.lock().unwrap().projects = vec![json!({
            "id":native_id,
            "name":"UUID workspace",
            "roots":[{"path":directory}]
        })];

        let (list_status, projects) =
            api_request(&fixture, Method::GET, "/api/projects", Value::Null).await;
        assert_eq!(list_status, StatusCode::OK);
        let key = projects["projects"][0]["key"].as_str().unwrap().to_owned();
        assert!(key.len() <= 128);

        let (trust_status, trust) = api_request(
            &fixture,
            Method::POST,
            "/api/projects/trust",
            json!({"key":key,"confirmed":false}),
        )
        .await;
        assert_eq!(trust_status, StatusCode::OK, "{trust}");
        assert_eq!(trust["required"], false);

        let (create_status, result) = api_request(
            &fixture,
            Method::POST,
            "/api/sessions",
            json!({"id":Uuid::new_v4(),"project":key,"title":"UUID project chat"}),
        )
        .await;
        assert_eq!(create_status, StatusCode::OK, "{result}");
        assert!(
            fixture
                .fake
                .state
                .lock()
                .unwrap()
                .methods
                .iter()
                .any(
                    |(method, params)| method == "thread/start" && params["projectId"] == native_id
                )
        );
    }

    #[tokio::test]
    async fn excludes_untrusted_native_projects_without_exposing_their_paths() {
        let fixture = api_fixture(None);
        let directory = fixture._temp.path().join("untrusted-workspace");
        add_trusted_native_project(&fixture, &directory);
        fixture.fake.state.lock().unwrap().trusted = false;

        let (status, value) = api_request(
            &fixture,
            Method::GET,
            "/api/projects?entry=desktop",
            Value::Null,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(value["projects"], json!([]));
        assert_eq!(value["canBrowse"], true);
    }

    #[tokio::test]
    async fn loopback_browser_creates_one_directory_and_registry_does_not_claim_native_registration()
     {
        let fixture = api_fixture(None);
        let root = fixture._temp.path().join("picker-root");
        std::fs::create_dir(&root).unwrap();
        let (browse_status, browse) = api_request(
            &fixture,
            Method::POST,
            "/api/projects/browse",
            json!({"host":"local","path":root,"hidden":false,"name":null,"identity":null}),
        )
        .await;
        assert_eq!(browse_status, StatusCode::OK, "{browse}");
        let (created_status, created) = api_request(
            &fixture,
            Method::POST,
            "/api/projects/browse",
            json!({
                "host":"local",
                "path":root,
                "hidden":false,
                "name":"new-workspace",
                "identity":browse["identity"]
            }),
        )
        .await;
        assert_eq!(created_status, StatusCode::OK, "{created}");
        let selected = PathBuf::from(created["path"].as_str().unwrap());
        assert!(selected.is_dir());
        assert_eq!(
            created["parent"],
            bridge_platform::inspect_local_directory(&root)
                .unwrap()
                .canonical_path
        );

        let key = register_local_directory(&fixture, &selected).await;
        assert!(key.starts_with("local|directory:"));
        let (status, projects) =
            api_request(&fixture, Method::GET, "/api/projects", Value::Null).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(projects["canBrowse"], true);
        assert_eq!(projects["projects"].as_array().unwrap().len(), 1);
        assert_eq!(projects["projects"][0]["key"], key);
        assert_eq!(projects["projects"][0]["nativeProject"], false);
        assert!(
            fixture
                .fake
                .state
                .lock()
                .unwrap()
                .methods
                .iter()
                .all(|(method, _)| method != "thread/start")
        );
    }

    #[tokio::test]
    async fn registration_rejects_unbound_directory_creation() {
        let fixture = api_fixture(None);
        let path = fixture._temp.path().join("not-created");
        let (status, value) = api_request(
            &fixture,
            Method::POST,
            "/api/projects",
            json!({"path":path,"createDirectory":true,"host":"local"}),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(!path.exists());
        assert!(value["error"].as_str().is_some());
    }

    #[tokio::test]
    async fn registered_directory_trust_requires_confirmation_and_exact_user_layer_write() {
        let fixture = api_fixture(None);
        let path = fixture._temp.path().join("trust-workspace");
        std::fs::create_dir(&path).unwrap();
        let key = register_local_directory(&fixture, &path).await;
        fixture.fake.state.lock().unwrap().trusted = false;

        let (preflight_status, preflight) = api_request(
            &fixture,
            Method::POST,
            "/api/projects/trust",
            json!({"key":key,"confirmed":false}),
        )
        .await;
        assert_eq!(preflight_status, StatusCode::OK, "{preflight}");
        assert_eq!(preflight["required"], true);
        assert_eq!(preflight["trusted"], false);
        let confirmation = preflight["confirmation"].as_str().unwrap().to_owned();
        assert!(
            fixture
                .fake
                .state
                .lock()
                .unwrap()
                .methods
                .iter()
                .all(|(method, _)| method != "config/batchWrite")
        );

        let (write_status, written) = api_request(
            &fixture,
            Method::POST,
            "/api/projects/trust",
            json!({"key":key,"confirmed":true,"confirmation":confirmation}),
        )
        .await;
        assert_eq!(write_status, StatusCode::OK, "{written}");
        assert_eq!(written["trusted"], true);
        assert_eq!(written["required"], false);
        let state = fixture.fake.state.lock().unwrap();
        let writes = state
            .methods
            .iter()
            .filter(|(method, _)| method == "config/batchWrite")
            .collect::<Vec<_>>();
        assert_eq!(writes.len(), 1);
        assert_eq!(writes[0].1["edits"].as_array().unwrap().len(), 1);
        assert_eq!(
            writes[0].1["edits"][0]["keyPath"],
            format!(
                "projects.{}.trust_level",
                serde_json::to_string(
                    &bridge_platform::inspect_local_directory(&path)
                        .unwrap()
                        .canonical_path
                )
                .unwrap()
            )
        );
        assert_eq!(writes[0].1["edits"][0]["value"], "trusted");
        assert_eq!(writes[0].1["edits"][0]["mergeStrategy"], "replace");
        assert_eq!(writes[0].1["expectedVersion"], "config-version-1");
        assert_eq!(writes[0].1["reloadUserConfig"], true);
        assert!(state.methods.iter().any(|(method, params)| {
            method == "config/read" && params["includeLayers"] == true
        }));
    }

    #[tokio::test]
    async fn registered_project_trust_fails_closed_without_one_versioned_user_layer() {
        let fixture = api_fixture(None);
        let path = fixture._temp.path().join("layer-workspace");
        std::fs::create_dir(&path).unwrap();
        let key = register_local_directory(&fixture, &path).await;
        fixture.fake.state.lock().unwrap().trusted = false;
        let (preflight_status, preflight) = api_request(
            &fixture,
            Method::POST,
            "/api/projects/trust",
            json!({"key":key,"confirmed":false}),
        )
        .await;
        assert_eq!(preflight_status, StatusCode::OK, "{preflight}");
        fixture.fake.state.lock().unwrap().config_layers = Vec::new();

        let (status, _) = api_request(
            &fixture,
            Method::POST,
            "/api/projects/trust",
            json!({
                "key":key,
                "confirmed":true,
                "confirmation":preflight["confirmation"]
            }),
        )
        .await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert!(
            fixture
                .fake
                .state
                .lock()
                .unwrap()
                .methods
                .iter()
                .all(|(method, _)| method != "config/batchWrite")
        );
    }

    #[tokio::test]
    async fn registered_project_trust_rejects_ambiguous_user_layers() {
        let fixture = api_fixture(None);
        let path = fixture._temp.path().join("ambiguous-layer-workspace");
        std::fs::create_dir(&path).unwrap();
        let key = register_local_directory(&fixture, &path).await;
        fixture.fake.state.lock().unwrap().trusted = false;
        let (_, preflight) = api_request(
            &fixture,
            Method::POST,
            "/api/projects/trust",
            json!({"key":key,"confirmed":false}),
        )
        .await;
        let layer = json!({
            "name":{"type":"user","profile":null},
            "disabledReason":null,
            "version":"config-version-1"
        });
        fixture.fake.state.lock().unwrap().config_layers = vec![layer.clone(), layer];

        let (status, _) = api_request(
            &fixture,
            Method::POST,
            "/api/projects/trust",
            json!({
                "key":key,
                "confirmed":true,
                "confirmation":preflight["confirmation"]
            }),
        )
        .await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert!(
            fixture
                .fake
                .state
                .lock()
                .unwrap()
                .methods
                .iter()
                .all(|(method, _)| method != "config/batchWrite")
        );
    }

    #[tokio::test]
    async fn unknown_trust_write_is_not_replayed() {
        let fixture = api_fixture(Some("config/batchWrite"));
        let path = fixture._temp.path().join("unknown-trust-workspace");
        std::fs::create_dir(&path).unwrap();
        let key = register_local_directory(&fixture, &path).await;
        fixture.fake.state.lock().unwrap().trusted = false;
        let (_, preflight) = api_request(
            &fixture,
            Method::POST,
            "/api/projects/trust",
            json!({"key":key,"confirmed":false}),
        )
        .await;

        let (status, _) = api_request(
            &fixture,
            Method::POST,
            "/api/projects/trust",
            json!({
                "key":key,
                "confirmed":true,
                "confirmation":preflight["confirmation"]
            }),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(
            fixture
                .fake
                .state
                .lock()
                .unwrap()
                .methods
                .iter()
                .filter(|(method, _)| method == "config/batchWrite")
                .count(),
            1
        );
    }

    #[tokio::test]
    async fn registered_directory_key_requires_native_project_list_match_before_creation() {
        let fixture = api_fixture(None);
        let directory = fixture._temp.path().join("registered-workspace");
        std::fs::create_dir(&directory).unwrap();
        let key = register_local_directory(&fixture, &directory).await;
        add_trusted_native_project(&fixture, &directory);

        let (list_status, listed) =
            api_request(&fixture, Method::GET, "/api/projects", Value::Null).await;
        assert_eq!(list_status, StatusCode::OK);
        assert_eq!(listed["projects"].as_array().unwrap().len(), 1);
        assert_eq!(listed["projects"][0]["key"], key);
        assert_eq!(listed["projects"][0]["nativeProject"], true);

        let (status, result) = api_request(
            &fixture,
            Method::POST,
            "/api/sessions",
            json!({"id":Uuid::new_v4(),"project":key,"title":"Registered chat"}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{result}");
        let state = fixture.fake.state.lock().unwrap();
        let start = state
            .methods
            .iter()
            .find(|(method, _)| method == "thread/start")
            .unwrap();
        assert_eq!(start.1["projectId"], "native-project-id");
        assert!(
            state
                .methods
                .iter()
                .any(|(method, _)| method == "project/list")
        );
    }

    #[tokio::test]
    async fn unregistered_app_server_project_is_never_fabricated_from_a_directory_key() {
        let fixture = api_fixture(None);
        let directory = fixture._temp.path().join("not-native-workspace");
        std::fs::create_dir(&directory).unwrap();
        let key = register_local_directory(&fixture, &directory).await;

        let (status, _) = api_request(
            &fixture,
            Method::POST,
            "/api/sessions",
            json!({"id":Uuid::new_v4(),"project":key,"title":"Do not create"}),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert!(
            fixture
                .fake
                .state
                .lock()
                .unwrap()
                .methods
                .iter()
                .all(|(method, _)| method != "thread/start")
        );
    }

    #[tokio::test]
    async fn stale_registered_directory_key_cannot_be_trusted_or_created() {
        let fixture = api_fixture(None);
        let directory = fixture._temp.path().join("replaceable-workspace");
        std::fs::create_dir(&directory).unwrap();
        let key = register_local_directory(&fixture, &directory).await;
        std::fs::rename(&directory, fixture._temp.path().join("original-workspace")).unwrap();
        std::fs::create_dir(&directory).unwrap();

        let (trust_status, _) = api_request(
            &fixture,
            Method::POST,
            "/api/projects/trust",
            json!({"key":key,"confirmed":false}),
        )
        .await;
        assert_eq!(trust_status, StatusCode::CONFLICT);
        let (create_status, _) = api_request(
            &fixture,
            Method::POST,
            "/api/sessions",
            json!({"id":Uuid::new_v4(),"project":key,"title":"Stale"}),
        )
        .await;
        assert_eq!(create_status, StatusCode::CONFLICT);
        assert_eq!(fixture.fake.state.lock().unwrap().launches, 0);
    }

    #[tokio::test]
    async fn paginates_native_projects_and_stops_on_repeated_cursors() {
        let fixture = api_fixture(None);
        let directory = fixture._temp.path().join("trusted-workspace");
        std::fs::create_dir_all(&directory).unwrap();
        let project = json!({
            "id":"native-project-id",
            "name":"Trusted workspace",
            "roots":[{"path":directory}]
        });
        fixture.fake.state.lock().unwrap().project_pages = vec![
            json!({"data":[project],"nextCursor":"next-page"}),
            json!({"data":[],"nextCursor":null}),
        ];
        let (status, value) =
            api_request(&fixture, Method::GET, "/api/projects", Value::Null).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(value["projects"].as_array().unwrap().len(), 1);
        assert_eq!(
            fixture
                .fake
                .state
                .lock()
                .unwrap()
                .methods
                .iter()
                .filter(|(method, _)| method == "project/list")
                .count(),
            2
        );

        let repeated = api_fixture(None);
        repeated.fake.state.lock().unwrap().project_pages = vec![
            json!({"data":[],"nextCursor":"same-cursor"}),
            json!({"data":[],"nextCursor":"same-cursor"}),
        ];
        let (status, value) =
            api_request(&repeated, Method::GET, "/api/projects", Value::Null).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(value["projects"], json!([]));
        assert!(value["projectWarning"].as_str().is_some());
    }

    #[tokio::test]
    async fn native_project_creation_revalidates_trust_identity_and_project_id() {
        let fixture = api_fixture(None);
        let directory = fixture._temp.path().join("trusted-workspace");
        add_trusted_native_project(&fixture, &directory);
        let (_, projects) = api_request(
            &fixture,
            Method::GET,
            "/api/projects?entry=desktop",
            Value::Null,
        )
        .await;
        let key = projects["projects"][0]["key"].as_str().unwrap().to_owned();
        let (trust_status, trust) = api_request(
            &fixture,
            Method::POST,
            "/api/projects/trust",
            json!({"key":key,"confirmed":false}),
        )
        .await;
        assert_eq!(trust_status, StatusCode::OK);
        assert_eq!(trust["required"], false);

        let request_id = Uuid::new_v4();
        let (status, result) = api_request(
            &fixture,
            Method::POST,
            "/api/sessions",
            json!({"id":request_id,"project":key,"title":"Project chat","kind":"desktop"}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{result}");
        assert_eq!(result["host"], "local");
        let state = fixture.fake.state.lock().unwrap();
        assert_eq!(
            state.cwd.as_deref(),
            Some(
                bridge_platform::inspect_local_directory(&directory)
                    .unwrap()
                    .canonical_path
                    .as_str()
            )
        );
        let start = state
            .methods
            .iter()
            .find(|(method, _)| method == "thread/start")
            .unwrap();
        assert_eq!(start.1["projectId"], "native-project-id");
        assert_eq!(start.1["historyMode"], "paginated");
        assert_eq!(state.methods.last().unwrap().0, "thread/turns/list");
    }

    #[tokio::test]
    async fn unsupported_project_creation_schema_is_rejected_before_thread_start() {
        let fixture = api_fixture(None);
        let directory = fixture._temp.path().join("trusted-workspace");
        add_trusted_native_project(&fixture, &directory);
        let (_, projects) = api_request(&fixture, Method::GET, "/api/projects", Value::Null).await;
        let key = projects["projects"][0]["key"].as_str().unwrap().to_owned();
        fixture.fake.state.lock().unwrap().supports_projects = false;

        let (status, _) = api_request(
            &fixture,
            Method::POST,
            "/api/sessions",
            json!({"id":Uuid::new_v4(),"project":key,"title":"Project chat"}),
        )
        .await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert!(
            fixture
                .fake
                .state
                .lock()
                .unwrap()
                .methods
                .iter()
                .all(|(method, _)| method != "thread/start")
        );
    }

    #[tokio::test]
    async fn rejects_stale_native_project_key_after_directory_replacement() {
        let fixture = api_fixture(None);
        let directory = fixture._temp.path().join("trusted-workspace");
        add_trusted_native_project(&fixture, &directory);
        let (_, projects) = api_request(
            &fixture,
            Method::GET,
            "/api/projects?entry=desktop",
            Value::Null,
        )
        .await;
        let key = projects["projects"][0]["key"].as_str().unwrap().to_owned();
        std::fs::rename(&directory, fixture._temp.path().join("moved-workspace")).unwrap();
        std::fs::create_dir(&directory).unwrap();

        let (status, _) = api_request(
            &fixture,
            Method::POST,
            "/api/sessions",
            json!({"id":Uuid::new_v4(),"project":key,"title":"Project chat"}),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert!(
            fixture
                .fake
                .state
                .lock()
                .unwrap()
                .methods
                .iter()
                .all(|(method, _)| method != "thread/start")
        );
    }

    #[tokio::test]
    async fn project_directory_replacement_during_app_server_launch_never_starts_thread() {
        let fixture = api_fixture(None);
        let directory = fixture._temp.path().join("trusted-workspace");
        add_trusted_native_project(&fixture, &directory);
        let (_, projects) = api_request(
            &fixture,
            Method::GET,
            "/api/projects?entry=desktop",
            Value::Null,
        )
        .await;
        let key = projects["projects"][0]["key"].as_str().unwrap().to_owned();
        fixture
            .fake
            .state
            .lock()
            .unwrap()
            .replace_directory_after_launch = Some(directory);

        let (status, _) = api_request(
            &fixture,
            Method::POST,
            "/api/sessions",
            json!({"id":Uuid::new_v4(),"project":key,"title":"Project chat"}),
        )
        .await;

        assert_eq!(status, StatusCode::CONFLICT);
        let state = fixture.fake.state.lock().unwrap();
        assert!(
            state
                .methods
                .iter()
                .all(|(method, _)| method != "thread/start")
        );
        assert_eq!(state.closes, state.launches);
    }

    #[tokio::test]
    async fn lan_listener_rejects_local_project_paths_before_runtime_access() {
        let mut fixture = api_fixture(None);
        Arc::get_mut(&mut fixture.service).unwrap().local_management = false;
        let (projects_status, projects) =
            api_request(&fixture, Method::GET, "/api/projects", Value::Null).await;
        assert_eq!(projects_status, StatusCode::OK);
        assert_eq!(projects["projects"], json!([]));
        assert_eq!(projects["createModels"], false);
        let (_, cli) =
            api_request(&fixture, Method::GET, "/api/projects?kind=cli", Value::Null).await;
        assert_eq!(cli["projects"], json!([]));
        assert_eq!(cli["canBrowse"], false);
        for (route, body) in [
            (
                "/api/projects",
                json!({"kind":"cli","host":"local","path":fixture._temp.path()}),
            ),
            (
                "/api/sessions",
                json!({"id":Uuid::new_v4(),"kind":"cli","project":"cli|local|directory:fake","title":""}),
            ),
        ] {
            assert_eq!(
                api_request(&fixture, Method::POST, route, body).await.0,
                StatusCode::FORBIDDEN
            );
        }
        let models = "/api/projects/models?kind=desktop&project=local%7Cindependent";
        assert_eq!(
            api_request(&fixture, Method::GET, models, Value::Null)
                .await
                .0,
            StatusCode::FORBIDDEN
        );
        let request = json!({"id":Uuid::new_v4(),"project":"local|independent","title":"",
            "model":"manual","manualModel":true,"modelCatalogIdentity":"forged"});
        assert_eq!(
            api_request(&fixture, Method::POST, "/api/sessions", request)
                .await
                .0,
            StatusCode::FORBIDDEN
        );
        let (trust_status, _) = api_request(
            &fixture,
            Method::POST,
            "/api/projects/trust",
            json!({"key":"local|app-server:x:y","confirmed":false}),
        )
        .await;
        assert_eq!(trust_status, StatusCode::FORBIDDEN);
        let (browse_status, _) = api_request(
            &fixture,
            Method::POST,
            "/api/projects/browse",
            json!({"host":"local","path":null,"hidden":false,"name":null,"identity":null}),
        )
        .await;
        assert_eq!(browse_status, StatusCode::FORBIDDEN);
        let (register_status, _) = api_request(
            &fixture,
            Method::POST,
            "/api/projects",
            json!({"path":fixture._temp.path(),"createDirectory":false,"host":"local"}),
        )
        .await;
        assert_eq!(register_status, StatusCode::FORBIDDEN);
        let (create_status, _) = api_request(
            &fixture,
            Method::POST,
            "/api/sessions",
            json!({"id":Uuid::new_v4(),"project":"local|app-server:x:y","title":"Project chat"}),
        )
        .await;
        assert_eq!(create_status, StatusCode::FORBIDDEN);
        assert_eq!(fixture.fake.state.lock().unwrap().launches, 0);

        let (independent_status, _) = api_request(
            &fixture,
            Method::POST,
            "/api/sessions",
            json!({"id":Uuid::new_v4(),"project":"local|independent","title":""}),
        )
        .await;
        assert_eq!(independent_status, StatusCode::OK);
    }

    #[tokio::test]
    async fn post_sessions_creates_private_empty_app_thread_and_reuses_complete_receipt() {
        let fixture = api_fixture(None);
        let request_id = Uuid::new_v4();
        let body = json!({"id":request_id,"project":"local|independent","title":"New chat","kind":"desktop"});
        let (status, result) =
            api_request(&fixture, Method::POST, "/api/sessions", body.clone()).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            result["id"],
            fixture.fake.state.lock().unwrap().thread_id.to_string()
        );
        assert_eq!(result["host"], "local");
        assert_eq!(result["opened"], true);
        let cwd = fixture.fake.state.lock().unwrap().cwd.clone().unwrap();
        let expected = fixture
            .service
            .profile_root
            .join("independent-chats")
            .join(request_id.to_string())
            .canonicalize()
            .unwrap();
        assert_eq!(PathBuf::from(&cwd), expected);
        assert!(expected.starts_with(&fixture.service.profile_root));
        let methods = fixture.fake.state.lock().unwrap().methods.clone();
        assert_eq!(
            methods
                .iter()
                .map(|(method, _)| method.as_str())
                .collect::<Vec<_>>(),
            vec![
                "thread/start",
                "thread/name/set",
                "thread/read",
                "thread/turns/list"
            ]
        );
        assert_eq!(methods[0].1["historyMode"], "paginated");
        assert_eq!(methods[0].1["ephemeral"], false);
        assert!(methods[0].1.get("model").is_none());
        assert!(methods[0].1.get("projectId").is_none());
        assert_eq!(fixture.fake.state.lock().unwrap().closes, 1);

        let (again, repeated) = api_request(&fixture, Method::POST, "/api/sessions", body).await;
        assert_eq!(again, StatusCode::OK);
        assert_eq!(repeated, result);
        let state = fixture.fake.state.lock().unwrap();
        assert_eq!(state.launches, 1);
        assert_eq!(state.methods.len(), 4);
        assert_eq!(state.opens, 2);
    }

    #[tokio::test]
    async fn empty_title_materializes_section_without_starting_a_turn() {
        let fixture = api_fixture(None);
        let body = json!({"id":Uuid::new_v4(),"project":"local|independent","title":""});
        let (status, _) = api_request(&fixture, Method::POST, "/api/sessions", body.clone()).await;
        assert_eq!(status, StatusCode::OK);
        let methods = fixture.fake.state.lock().unwrap().methods.clone();
        assert_eq!(
            methods
                .iter()
                .map(|(method, _)| method.as_str())
                .collect::<Vec<_>>(),
            vec![
                "thread/start",
                "thread/read",
                "thread/section/move",
                "thread/read",
                "thread/turns/list"
            ]
        );
        assert!(methods.iter().all(|(method, _)| method != "turn/start"));
        assert_eq!(methods[3].1["includeTurns"], false);
        assert_eq!(methods[4].1["itemsView"], "notLoaded");
        let (duplicate, _) = api_request(
            &fixture,
            Method::POST,
            "/api/sessions",
            json!({"id":body["id"],"project":"local|independent","title":""}),
        )
        .await;
        assert_eq!(duplicate, StatusCode::OK);
        let after_duplicate = fixture.fake.state.lock().unwrap().methods.clone();
        assert_eq!(
            after_duplicate
                .iter()
                .filter(|(method, _)| method == "thread/section/move")
                .count(),
            1
        );
        assert_eq!(
            after_duplicate
                .iter()
                .filter(|(method, _)| method == "thread/start")
                .count(),
            1
        );
    }

    #[tokio::test]
    async fn continuation_requires_auth_csrf_and_a_joined_local_thread() {
        let fixture = api_fixture(None);
        let thread = Uuid::new_v4();
        seed_codex_history(&fixture, thread);
        let path = format!("/api/sessions/{thread}/continue-task");
        let headers = [("origin", "http://127.0.0.1:18765")];
        assert_eq!(
            raw_request(&fixture, Method::POST, &path, &headers, false)
                .await
                .0,
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            raw_request(&fixture, Method::POST, &path, &headers, true)
                .await
                .0,
            StatusCode::FORBIDDEN
        );
        let body = json!({"id":Uuid::new_v4(), "turnId":"interrupted"});
        for query in ["?host=ssh", "?entry=other"] {
            let url = format!("{path}{query}");
            assert_eq!(
                api_request(&fixture, Method::POST, &url, body.clone())
                    .await
                    .0,
                StatusCode::BAD_REQUEST
            );
        }
        for turn in [" ", "a\nb", &"a".repeat(257)] {
            let invalid = json!({"id":Uuid::new_v4(),"turnId":turn});
            assert_eq!(
                api_request(&fixture, Method::POST, &path, invalid).await.0,
                StatusCode::BAD_REQUEST
            );
        }
        let mut injected = body.clone();
        injected["input"] = json!([]);
        assert_eq!(
            api_request(&fixture, Method::POST, &path, injected).await.0,
            StatusCode::UNPROCESSABLE_ENTITY
        );
        assert_eq!(
            api_request(&fixture, Method::POST, &path, body).await.0,
            StatusCode::CONFLICT
        );
        assert!(fixture.service.live_sessions.read().await.is_empty());
    }

    #[tokio::test]
    async fn work_modes_require_live_local_sessions_and_goal_changes_require_csrf() {
        let fixture = api_fixture(None);
        let thread = Uuid::new_v4();
        seed_codex_history(&fixture, thread);
        let path = format!("/api/sessions/{thread}");
        let send = format!("{path}/send");
        for mode in ["plan", "goal"] {
            let body = json!({"id":Uuid::new_v4(), "text":"test", "workMode":mode});
            assert_eq!(
                api_request(&fixture, Method::POST, &send, body.clone())
                    .await
                    .0,
                StatusCode::CONFLICT
            );
            assert_eq!(
                api_request(&fixture, Method::POST, &format!("{send}?host=ssh"), body)
                    .await
                    .0,
                StatusCode::BAD_REQUEST
            );
        }
        for field in ["skills", "attachments", "mode", "text"] {
            let mut body = json!({"id":Uuid::new_v4(), "text":"test", "workMode":"goal"});
            body[field] = match field {
                "mode" => json!("steer"),
                "text" => json!("x".repeat(4001)),
                _ => json!([Uuid::new_v4()]),
            };
            let (status, value) = api_request(&fixture, Method::POST, &send, body).await;
            assert_eq!(status, StatusCode::BAD_REQUEST);
            assert_eq!(value["code"], "send_not_submitted");
        }
        for action in ["status", "edit", "cancel"] {
            let url = format!("{path}/goal/{action}");
            let headers = [("origin", "http://127.0.0.1:18765")];
            assert_eq!(
                raw_request(&fixture, Method::POST, &url, &headers, false)
                    .await
                    .0,
                StatusCode::UNAUTHORIZED
            );
            assert_eq!(
                raw_request(&fixture, Method::POST, &url, &headers, true)
                    .await
                    .0,
                StatusCode::FORBIDDEN
            );
            let mut body = json!({"id":Uuid::new_v4(),"expected":{"objective":"test","status":"paused","createdAt":1}});
            match action {
                "status" => body["status"] = json!("active"),
                "edit" => body["objective"] = json!("edit"),
                _ => {}
            }
            assert_eq!(
                api_request(&fixture, Method::POST, &url, body.clone())
                    .await
                    .0,
                StatusCode::CONFLICT
            );
            assert_eq!(
                api_request(&fixture, Method::POST, &format!("{url}?entry=other"), body)
                    .await
                    .0,
                StatusCode::BAD_REQUEST
            );
        }
        assert!(fixture.service.live_sessions.read().await.is_empty());
    }

    #[tokio::test]
    async fn send_validates_bounded_skill_ids_and_attachment_ids_before_live_access() {
        let fixture = api_fixture(None);
        let thread = Uuid::new_v4();
        let endpoint = format!("/api/sessions/{thread}/send");
        let base = json!({"id":Uuid::new_v4(),"text":"hello"});

        let mut with_skills = base.clone();
        with_skills["skills"] = json!(["skill-a", "skill-b"]);
        let (status, body) = api_request(&fixture, Method::POST, &endpoint, with_skills).await;
        assert_eq!(status, StatusCode::CONFLICT, "{body}");
        assert_eq!(body["error"], "请先明确恢复此 Codex 会话");

        let mut too_many_skills = base.clone();
        too_many_skills["skills"] = json!(["a", "b", "c", "d", "e", "f", "g", "h", "i"]);
        let (status, body) = api_request(&fixture, Method::POST, &endpoint, too_many_skills).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(body["code"], "send_not_submitted");

        let mut with_attachments = base;
        with_attachments["attachments"] = json!(["file-id"]);
        let (status, body) = api_request(&fixture, Method::POST, &endpoint, with_attachments).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(body["code"], "send_not_submitted");
        assert!(fixture.service.live_sessions.read().await.is_empty());
    }

    #[tokio::test]
    async fn upload_routes_keep_auth_csrf_and_route_specific_body_limit() {
        let fixture = api_fixture(None);
        let uri = format!(
            "/api/sessions/{}/uploads?host=local&id={}&name=large.bin",
            Uuid::new_v4(),
            Uuid::new_v4()
        );
        let make_request = |authenticated: bool, csrf: bool| {
            let mut builder = Request::builder()
                .method(Method::POST)
                .uri(&uri)
                .header("host", "127.0.0.1:18765")
                .header("origin", "http://127.0.0.1:18765")
                .header("content-type", "application/octet-stream");
            if authenticated {
                builder = builder.header("cookie", &fixture.cookie);
            }
            if csrf {
                builder = builder.header("x-csrf-token", &fixture.csrf);
            }
            builder.body(Body::from(vec![b'x'; 96 * 1024])).unwrap()
        };

        let unauthenticated = router(fixture.service.clone())
            .oneshot(make_request(false, false))
            .await
            .unwrap();
        assert_eq!(unauthenticated.status(), StatusCode::UNAUTHORIZED);

        let without_csrf = router(fixture.service.clone())
            .oneshot(make_request(true, false))
            .await
            .unwrap();
        assert_eq!(without_csrf.status(), StatusCode::FORBIDDEN);

        let authenticated = router(fixture.service.clone())
            .oneshot(make_request(true, true))
            .await
            .unwrap();
        assert_eq!(authenticated.status(), StatusCode::CONFLICT);
    }

    #[test]
    fn native_image_history_replaces_private_paths_with_scoped_preview_ids() {
        let directory = tempfile::tempdir().unwrap();
        let store = crate::uploads::UploadStore::new(directory.path());
        let thread = Uuid::new_v4();
        let other_thread = Uuid::new_v4();
        let id = Uuid::new_v4();
        let other_id = Uuid::new_v4();
        let image = b"\x89PNG\r\n\x1a\nfixture";
        store.put(thread, id, "image.png", image).unwrap();
        store
            .put(other_thread, other_id, "other.png", image)
            .unwrap();
        let upload_dir = directory
            .path()
            .join("uploads")
            .join(thread.to_string())
            .join(id.to_string())
            .join("internal");
        let private_path = std::fs::read_dir(upload_dir)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path()
            .to_string_lossy()
            .into_owned();
        let other_upload_dir = directory
            .path()
            .join("uploads")
            .join(other_thread.to_string())
            .join(other_id.to_string())
            .join("internal");
        let other_private_path = std::fs::read_dir(other_upload_dir)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path()
            .to_string_lossy()
            .into_owned();
        let mut message = json!({"attachments":[
            {"type":"localImage","path":private_path},
            {"type":"localImage","path":other_private_path},
            {"type":"file","path":"project/reference.txt"}
        ]});

        annotate_message_images(&store, thread, &mut message);

        assert_eq!(message["attachments"].as_array().unwrap().len(), 2);
        assert_eq!(message["attachments"][0]["uploadId"], id.to_string());
        assert_eq!(message["attachments"][0]["type"], "localImage");
        assert!(message["attachments"][0].get("path").is_none());
        assert_eq!(message["attachments"][1]["path"], "project/reference.txt");
    }

    #[tokio::test]
    async fn file_transfer_policy_requires_login_csrf_and_bounds_whole_project_downloads() {
        let fixture = api_fixture(None);
        let thread = Uuid::new_v4();
        seed_codex_history(&fixture, thread);
        let path = "/api/file-transfer";
        let route = router(fixture.service.clone());
        let anonymous = Request::builder()
            .uri(path)
            .header("host", "127.0.0.1:18765");
        let response = route
            .clone()
            .oneshot(anonymous.body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        let update = json!({"clickDownloadMiB":1});
        let no_csrf = Request::builder()
            .method(Method::POST)
            .uri(path)
            .header("host", "127.0.0.1:18765")
            .header("origin", "http://127.0.0.1:18765")
            .header("cookie", &fixture.cookie)
            .header("content-type", "application/json")
            .body(Body::from(update.to_string()))
            .unwrap();
        assert_eq!(
            route.clone().oneshot(no_csrf).await.unwrap().status(),
            StatusCode::FORBIDDEN
        );
        for invalid in [
            json!(null),
            json!([1]),
            json!({"clickDownloadMiB":true}),
            json!({"clickDownloadMiB":1.5}),
            json!({"clickDownloadMiB":0}),
            json!({"clickDownloadMiB":1048577}),
            json!({"clickDownloadMiB":2, "root":"/"}),
        ] {
            assert_eq!(
                api_request(&fixture, Method::POST, path, invalid).await.0,
                StatusCode::BAD_REQUEST
            );
        }
        assert_eq!(
            api_request(&fixture, Method::GET, path, Value::Null).await,
            (StatusCode::OK, json!({"clickDownloadMiB":20}))
        );
        let file =
            std::fs::File::create(fixture.service.profile.codex_home.join("large.bin")).unwrap();
        file.set_len(1024 * 1024 + 1).unwrap();
        let base =
            format!("/api/sessions/{thread}/workspace/download?scope=project&path=large.bin");
        let range = |extra: &str| {
            Request::builder()
                .uri(format!("{base}{extra}"))
                .header("host", "127.0.0.1:18765")
                .header("cookie", &fixture.cookie)
                .header(header::RANGE, "bytes=0-9")
                .body(Body::empty())
                .unwrap()
        };
        assert_eq!(
            route.clone().oneshot(range("")).await.unwrap().status(),
            StatusCode::PARTIAL_CONTENT
        );
        assert_eq!(
            api_request(&fixture, Method::POST, path, update.clone()).await,
            (StatusCode::OK, update.clone())
        );
        assert_eq!(
            api_request(&fixture, Method::GET, path, Value::Null)
                .await
                .1,
            update
        );
        let (_, info) = api_request(
            &fixture,
            Method::GET,
            &format!("{base}&info=1"),
            Value::Null,
        )
        .await;
        assert_eq!(info["clickDownloadMiB"], 1);
        assert_eq!(info["downloadable"], true);
        for extra in ["", "&preview=1"] {
            assert_eq!(
                route.clone().oneshot(range(extra)).await.unwrap().status(),
                StatusCode::BAD_REQUEST
            );
        }
        assert_eq!(
            route
                .clone()
                .oneshot(range("&explicit=1"))
                .await
                .unwrap()
                .status(),
            StatusCode::PARTIAL_CONTENT
        );
        file.set_len(20 * 1024 * 1024 + 1).unwrap();
        assert_eq!(
            route.oneshot(range("&explicit=1")).await.unwrap().status(),
            StatusCode::BAD_REQUEST
        );
        assert_eq!(fixture.fake.state.lock().unwrap().launches, 0);
    }

    #[tokio::test]
    async fn workspace_download_authenticates_and_resumes_an_immutable_file() {
        let mut fixture = api_fixture(None);
        let thread = Uuid::new_v4();
        seed_codex_history(&fixture, thread);
        let file = fixture.service.profile.codex_home.join("中文 file.bin");
        std::fs::write(&file, b"0123456789").unwrap();
        let base = format!(
            "/api/sessions/{thread}/workspace/download?host=local&scope=project&path=%E4%B8%AD%E6%96%87%20file.bin"
        );
        let request = || {
            Request::builder()
                .uri(&base)
                .header(header::HOST, "127.0.0.1:18765")
        };
        let route = router(fixture.service.clone());
        let response = route
            .clone()
            .oneshot(request().body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        let authenticated = || request().header(header::COOKIE, &fixture.cookie);
        let partial = route
            .clone()
            .oneshot(
                authenticated()
                    .header(header::RANGE, "bytes=2-6")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(partial.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(partial.headers()[header::CONTENT_RANGE], "bytes 2-6/10");
        assert_eq!(partial.headers()[header::ACCEPT_RANGES], "bytes");
        assert_eq!(partial.headers()[header::CONTENT_LENGTH], "5");
        assert!(
            partial.headers()[header::CONTENT_DISPOSITION]
                .to_str()
                .unwrap()
                .contains("%E4%B8%AD%E6%96%87%20file")
        );
        let tag = partial.headers()[header::ETAG].clone();
        assert_eq!(
            tag,
            format!("\"sha256-{}\"", hex::encode(Sha256::digest(b"0123456789")))
        );
        let resume = || {
            authenticated()
                .header(header::RANGE, "bytes=7-")
                .header(header::IF_RANGE, &tag)
                .body(Body::empty())
                .unwrap()
        };
        let tail = route.clone().oneshot(resume()).await.unwrap();
        assert_eq!(tail.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(
            route.clone().oneshot(resume()).await.unwrap().status(),
            StatusCode::TOO_MANY_REQUESTS
        );
        std::fs::write(&file, b"rewritten").unwrap();
        assert_eq!(to_bytes(partial.into_body(), 16).await.unwrap(), "23456");
        assert_eq!(to_bytes(tail.into_body(), 16).await.unwrap(), "789");
        let changed = route.clone().oneshot(resume()).await.unwrap();
        assert_eq!(changed.status(), StatusCode::OK);
        assert_ne!(changed.headers()[header::ETAG], tag);
        assert_eq!(
            to_bytes(changed.into_body(), 16).await.unwrap(),
            "rewritten"
        );
        let invalid = route
            .oneshot(
                authenticated()
                    .header(header::RANGE, "bytes=10-")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(invalid.status(), StatusCode::RANGE_NOT_SATISFIABLE);
        assert_eq!(invalid.headers()[header::CONTENT_RANGE], "bytes */9");
        assert!(to_bytes(invalid.into_body(), 1).await.unwrap().is_empty());
        let (status, info) = api_request(
            &fixture,
            Method::GET,
            &format!("{base}&info=1"),
            Value::Null,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(info["clickDownloadMiB"], 20);
        assert_eq!(info["downloadable"], true);
        for invalid in [
            base.replace("scope=project", "scope=host"),
            base.replace("host=local", "host=ssh"),
            format!("{base}&archive=1"),
            format!("{base}&explicit=1&preview=1"),
            base.replace("path=", "path=../"),
        ] {
            let (status, _) = api_request(&fixture, Method::GET, &invalid, Value::Null).await;
            assert_eq!(status, StatusCode::BAD_REQUEST);
        }
        Arc::get_mut(&mut fixture.service).unwrap().local_management = false;
        let (status, _) = api_request(&fixture, Method::GET, &base, Value::Null).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        assert_eq!(fixture.fake.state.lock().unwrap().launches, 0);
    }

    #[tokio::test]
    async fn project_workspace_routes_are_local_authenticated_and_read_only() {
        let mut fixture = api_fixture(None);
        let thread = Uuid::new_v4();
        seed_codex_history(&fixture, thread);
        let root = &fixture.service.profile.codex_home;
        std::fs::write(root.join("reference.txt"), "metadata only").unwrap();

        let unauthenticated = router(fixture.service.clone())
            .oneshot(
                Request::builder()
                    .uri(format!(
                        "/api/sessions/{thread}/workspace?host=local&scope=project"
                    ))
                    .header("host", "127.0.0.1:18765")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(unauthenticated.status(), StatusCode::UNAUTHORIZED);

        let (list_status, listing) = api_request(
            &fixture,
            Method::GET,
            &format!("/api/sessions/{thread}/workspace?host=local&scope=project"),
            Value::Null,
        )
        .await;
        assert_eq!(list_status, StatusCode::OK, "{listing}");
        assert_eq!(listing["canUpload"], false);
        assert!(
            listing["entries"].as_array().unwrap().iter().any(|entry| {
                entry["name"] == "reference.txt" && entry["path"] == "reference.txt"
            })
        );
        let (view_status, viewed) = api_request(
            &fixture,
            Method::GET,
            &format!("/api/sessions/{thread}/workspace?host=local&scope=project&path=&hidden=true&search=&offset=0&sort=name-asc&view=1"),
            Value::Null,
        )
        .await;
        assert_eq!(view_status, StatusCode::OK, "{viewed}");
        assert_eq!(viewed["canUpload"], false);
        assert!(
            viewed["entries"].as_array().unwrap().iter().any(|entry| {
                entry["name"] == "reference.txt" && entry["path"] == "reference.txt"
            })
        );
        let (unknown_status, _) = api_request(
            &fixture,
            Method::GET,
            &format!("/api/sessions/{thread}/workspace?host=local&scope=project&view=1&unknown=1"),
            Value::Null,
        )
        .await;
        assert_eq!(unknown_status, StatusCode::BAD_REQUEST);
        let canonical_project = std::fs::canonicalize(root)
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let expected_project = if canonical_project
            .to_ascii_lowercase()
            .starts_with(r"\\?\unc\")
        {
            format!(r"\\{}", &canonical_project[8..])
        } else if let Some(project) = canonical_project.strip_prefix(r"\\?\") {
            project.to_owned()
        } else {
            canonical_project
        };
        assert_eq!(listing["project"], expected_project);

        let (info_status, info) = api_request(
            &fixture,
            Method::GET,
            &format!(
                "/api/sessions/{thread}/workspace/info?host=local&scope=project&path=reference.txt"
            ),
            Value::Null,
        )
        .await;
        assert_eq!(info_status, StatusCode::OK, "{info}");
        assert_eq!(info["projectPath"], "reference.txt");
        assert_eq!(
            info["absolutePath"],
            std::path::Path::new(&expected_project)
                .join("reference.txt")
                .to_string_lossy()
                .as_ref()
        );

        let (preview_status, preview) = api_request(
            &fixture,
            Method::GET,
            &format!(
                "/api/sessions/{thread}/workspace/preview?host=local&scope=project&path=reference.txt"
            ),
            Value::Null,
        )
        .await;
        assert_eq!(preview_status, StatusCode::OK, "{preview}");
        assert_eq!(preview["kind"], "text");
        assert_eq!(preview["text"], "metadata only");
        assert_eq!(preview["downloadable"], true);

        let (host_preview_status, _) = api_request(
            &fixture,
            Method::GET,
            &format!(
                "/api/sessions/{thread}/workspace/preview?host=local&scope=host&path=reference.txt"
            ),
            Value::Null,
        )
        .await;
        assert_eq!(host_preview_status, StatusCode::BAD_REQUEST);

        let (host_scope_status, _) = api_request(
            &fixture,
            Method::GET,
            &format!("/api/sessions/{thread}/workspace?host=local&scope=host"),
            Value::Null,
        )
        .await;
        assert_eq!(host_scope_status, StatusCode::BAD_REQUEST);

        let (unknown_thread_status, _) = api_request(
            &fixture,
            Method::GET,
            &format!("/api/sessions/{}/workspace?host=local", Uuid::new_v4()),
            Value::Null,
        )
        .await;
        assert_eq!(unknown_thread_status, StatusCode::NOT_FOUND);
        assert_eq!(fixture.fake.state.lock().unwrap().launches, 0);

        Arc::get_mut(&mut fixture.service).unwrap().local_management = false;
        let (lan_status, _) = api_request(
            &fixture,
            Method::GET,
            &format!("/api/sessions/{thread}/workspace?host=local&scope=project"),
            Value::Null,
        )
        .await;
        assert_eq!(lan_status, StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn rust_command_terminal_uses_project_boundary_and_idempotent_receipts() {
        let mut fixture = api_fixture(None);
        let thread = Uuid::new_v4();
        seed_codex_history(&fixture, thread);
        let (info_status, info) = api_request(
            &fixture,
            Method::GET,
            &format!("/api/sessions/{thread}/terminal?mode=command"),
            Value::Null,
        )
        .await;
        assert_eq!(info_status, StatusCode::OK, "{info}");
        assert_eq!(info["mode"], "command");
        let command = if cfg!(windows) {
            "echo hello"
        } else {
            "printf hello"
        };
        let id = Uuid::new_v4();
        let (start_status, start) = api_request(
            &fixture,
            Method::POST,
            &format!("/api/sessions/{thread}/terminal"),
            json!({"action":"start","id":id,"command":command}),
        )
        .await;
        assert_eq!(start_status, StatusCode::OK, "{start}");
        let (repeat_status, repeat) = api_request(
            &fixture,
            Method::POST,
            &format!("/api/sessions/{thread}/terminal"),
            json!({"action":"start","id":id,"command":command}),
        )
        .await;
        assert_eq!(repeat_status, StatusCode::OK, "{repeat}");
        let mut value = repeat;
        for _ in 0..20 {
            if value["running"] == false {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
            let (status, next) = api_request(
                &fixture,
                Method::GET,
                &format!("/api/sessions/{thread}/terminal?id={id}&after=0&waitMs=1000"),
                Value::Null,
            )
            .await;
            assert_eq!(status, StatusCode::OK, "{next}");
            value = next;
        }
        assert!(
            value["output"]
                .as_str()
                .unwrap_or_default()
                .contains("hello")
        );
        let (changed_status, _) = api_request(
            &fixture,
            Method::POST,
            &format!("/api/sessions/{thread}/terminal"),
            json!({"action":"start","id":id,"command":"echo changed"}),
        )
        .await;
        assert_eq!(changed_status, StatusCode::BAD_REQUEST);
        Arc::get_mut(&mut fixture.service).unwrap().local_management = false;
        let (lan_status, _) = api_request(
            &fixture,
            Method::GET,
            &format!("/api/sessions/{thread}/terminal"),
            Value::Null,
        )
        .await;
        assert_eq!(lan_status, StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn command_terminal_manages_existing_jobs_after_project_moves() {
        let mut fixture = api_fixture(None);
        let thread = Uuid::new_v4();
        seed_codex_history(&fixture, thread);
        let project = fixture._temp.path().join("command-project");
        std::fs::create_dir(&project).unwrap();
        rusqlite::Connection::open(
            fixture
                .service
                .profile
                .codex_home
                .join("state_fixture.sqlite"),
        )
        .unwrap()
        .execute(
            "UPDATE threads SET cwd=?1 WHERE id=?2",
            rusqlite::params![project.to_string_lossy(), thread.to_string()],
        )
        .unwrap();
        let route = format!("/api/sessions/{thread}/terminal?mode=command");
        let command = if cfg!(windows) {
            "echo ready"
        } else {
            "printf ready; exec sleep 30"
        };
        let id = Uuid::new_v4();
        let (status, value) = api_request(
            &fixture,
            Method::POST,
            &route,
            json!({"action":"start","id":id,"command":command}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{value}");
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let (status, value) = api_request(
                    &fixture,
                    Method::GET,
                    &format!("{route}&id={id}&after=0&waitMs=1000"),
                    Value::Null,
                )
                .await;
                assert_eq!(status, StatusCode::OK, "{value}");
                // Windows keeps the process cwd open; Unix also covers a live job.
                if value["output"].as_str().unwrap().contains("ready")
                    && (!cfg!(windows) || value["running"] == false)
                {
                    break;
                }
            }
        })
        .await
        .unwrap();
        std::fs::rename(&project, fixture._temp.path().join("moved-project")).unwrap();
        let (status, _) = api_request(&fixture, Method::GET, &route, Value::Null).await;
        assert!(matches!(
            status,
            StatusCode::BAD_REQUEST | StatusCode::NOT_FOUND
        ));
        let (status, _) = api_request(
            &fixture,
            Method::POST,
            &route,
            json!({"action":"start","id":Uuid::new_v4(),"command":command}),
        )
        .await;
        assert!(matches!(
            status,
            StatusCode::BAD_REQUEST | StatusCode::NOT_FOUND
        ));
        let (status, value) = api_request(
            &fixture,
            Method::GET,
            &format!("{route}&id={id}&after=0"),
            Value::Null,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{value}");
        assert!(value["output"].as_str().unwrap().contains("ready"));
        let (status, value) = api_request(
            &fixture,
            Method::POST,
            &route,
            json!({"action":"read","id":id}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{value}");
        let (status, _) = api_request(
            &fixture,
            Method::POST,
            &route,
            json!({"action":"read","id":id,"directory":"outside"}),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        let (status, value) = api_request(
            &fixture,
            Method::POST,
            &route,
            json!({"action":"stop","id":id}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{value}");
        assert_eq!(value["running"], false);
        let (status, _) = api_request(
            &fixture,
            Method::GET,
            &format!("{route}&id={}", Uuid::new_v4()),
            Value::Null,
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        Arc::get_mut(&mut fixture.service).unwrap().local_management = false;
        for action in ["read", "stop"] {
            let (status, _) = api_request(
                &fixture,
                Method::POST,
                &route,
                json!({"action":action,"id":id}),
            )
            .await;
            assert_eq!(status, StatusCode::FORBIDDEN);
        }
    }

    #[tokio::test]
    async fn command_terminal_stop_returns_only_output_after_the_requested_cursor() {
        let fixture = api_fixture(None);
        let thread = Uuid::new_v4();
        seed_codex_history(&fixture, thread);
        let route = format!("/api/sessions/{thread}/terminal?mode=command");
        let id = Uuid::new_v4();
        let command = if cfg!(windows) {
            "echo already-read"
        } else {
            "printf already-read"
        };
        let (status, value) = api_request(
            &fixture,
            Method::POST,
            &route,
            json!({"action":"start","id":id,"command":command}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{value}");
        let value = tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let (status, value) = api_request(
                    &fixture,
                    Method::GET,
                    &format!("{route}&id={id}&after=0&waitMs=1000"),
                    Value::Null,
                )
                .await;
                assert_eq!(status, StatusCode::OK, "{value}");
                if value["running"] == false {
                    break value;
                }
            }
        })
        .await
        .unwrap();
        assert!(value["output"].as_str().unwrap().contains("already-read"));
        let cursor = value["cursor"].as_u64().unwrap();
        assert!(cursor > 0);
        let (status, value) = api_request(
            &fixture,
            Method::POST,
            &route,
            json!({"action":"stop","id":id,"after":cursor}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{value}");
        assert_eq!(value["running"], false);
        assert_eq!(value["output"], "");
        assert_eq!(value["cursor"], cursor);
        assert_eq!(value["reset"], false);
    }

    #[tokio::test]
    async fn send_rejects_more_than_ten_project_references_before_live_access() {
        let fixture = api_fixture(None);
        let thread = Uuid::new_v4();
        let references = (0..11)
            .map(|index| {
                json!({"path":format!("file-{index}.txt"),"absolutePath":format!("C:\\project\\file-{index}.txt")})
            })
            .collect::<Vec<_>>();
        let (status, body) = api_request(
            &fixture,
            Method::POST,
            &format!("/api/sessions/{thread}/send"),
            json!({"id":Uuid::new_v4(),"text":"inspect","references":references}),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(body["code"], "send_not_submitted");
        assert!(fixture.service.live_sessions.read().await.is_empty());
    }

    #[tokio::test]
    async fn creation_needs_paginated_history_and_an_empty_latest_page() {
        for failure in ["old-history", "nonempty", "thread/turns/list"] {
            let fixture = api_fixture(Some(failure));
            let body =
                json!({"id":Uuid::new_v4(),"project":"local|independent","title":"New chat"});
            for attempt in 0..2 {
                let (status, _) =
                    api_request(&fixture, Method::POST, "/api/sessions", body.clone()).await;
                let recovered = failure == "thread/turns/list" && attempt == 1;
                assert_eq!(
                    status,
                    if recovered {
                        StatusCode::OK
                    } else {
                        StatusCode::CONFLICT
                    },
                    "{failure}"
                );
            }
            let state = fixture.fake.state.lock().unwrap();
            let count = |method: &str| {
                state
                    .methods
                    .iter()
                    .filter(|(name, _)| name == method)
                    .count()
            };
            assert_eq!(count("thread/start"), 1);
            assert_eq!(
                count("thread/name/set"),
                usize::from(failure != "old-history")
            );
            assert_eq!(count("turn/start"), 0);
            assert_eq!(state.opens, usize::from(failure == "thread/turns/list"));
        }
    }

    #[tokio::test]
    async fn created_incomplete_receipt_resumes_read_only_without_replaying_name_write() {
        let fixture = api_fixture(Some("thread/read"));
        let body = json!({"id":Uuid::new_v4(),"project":"local|independent","title":"Saved title"});
        let (first, _) = api_request(&fixture, Method::POST, "/api/sessions", body.clone()).await;
        assert_eq!(first, StatusCode::CONFLICT);
        let before = fixture.fake.state.lock().unwrap().methods.clone();
        assert_eq!(
            before
                .iter()
                .map(|(method, _)| method.as_str())
                .collect::<Vec<_>>(),
            vec!["thread/start", "thread/name/set", "thread/read"]
        );

        let (second, value) = api_request(&fixture, Method::POST, "/api/sessions", body).await;
        assert_eq!(second, StatusCode::OK);
        assert_eq!(
            value["id"],
            fixture.fake.state.lock().unwrap().thread_id.to_string()
        );
        let methods = fixture.fake.state.lock().unwrap().methods.clone();
        assert_eq!(
            methods
                .iter()
                .filter(|(method, _)| method == "thread/start")
                .count(),
            1
        );
        assert_eq!(
            methods
                .iter()
                .filter(|(method, _)| method == "thread/name/set")
                .count(),
            1
        );
        assert_eq!(
            methods
                .iter()
                .filter(|(method, _)| method == "thread/read")
                .count(),
            2
        );
    }

    #[tokio::test]
    async fn unknown_start_is_quarantined_and_unsupported_inputs_are_rejected() {
        let fixture = api_fixture(Some("thread/start"));
        let body = json!({"id":Uuid::new_v4(),"project":"local|independent","title":""});
        let (first, _) = api_request(&fixture, Method::POST, "/api/sessions", body.clone()).await;
        assert_eq!(first, StatusCode::CONFLICT);
        let (second, _) = api_request(&fixture, Method::POST, "/api/sessions", body).await;
        assert_eq!(second, StatusCode::CONFLICT);
        assert_eq!(
            fixture
                .fake
                .state
                .lock()
                .unwrap()
                .methods
                .iter()
                .filter(|(method, _)| method == "thread/start")
                .count(),
            1
        );

        for unsupported in [
            json!({"id":Uuid::new_v4(),"project":"local|project","title":""}),
            json!({"id":Uuid::new_v4(),"project":"local|independent","title":"","cwd":"C:/arbitrary"}),
            json!({"id":Uuid::new_v4(),"project":"local|independent","title":"","model":"gpt"}),
            json!({"id":Uuid::new_v4(),"project":"local|independent","title":"","kind":null}),
        ] {
            let (status, _) =
                api_request(&fixture, Method::POST, "/api/sessions", unsupported).await;
            assert!(matches!(
                status,
                StatusCode::NOT_IMPLEMENTED
                    | StatusCode::UNPROCESSABLE_ENTITY
                    | StatusCode::CONFLICT
            ));
        }
        let (remote, _) = api_request(
            &fixture,
            Method::POST,
            "/api/sessions?host=ssh",
            json!({"id":Uuid::new_v4(),"project":"local|independent","title":""}),
        )
        .await;
        assert_eq!(remote, StatusCode::NOT_IMPLEMENTED);
    }

    #[tokio::test]
    async fn registered_ssh_hosts_are_advertised_without_connecting_and_unwired_routes_fail_closed()
    {
        let fixture = api_fixture(None);
        seed_managed_ssh_hosts(
            &fixture,
            json!([
                {"hostId":"remote:one","alias":"user@build.example","displayName":"Build"},
                {"hostId":"remote:two","alias":"backup.example"},
                {"hostId":"remote:bad","alias":"-oProxyCommand=bad"},
                {"hostId":"remote:duplicate","alias":"first"},
                {"hostId":"remote:duplicate","alias":"second"}
            ]),
        );
        let thread = Uuid::from_u128(0x100);
        seed_codex_history(&fixture, thread);

        let (local_status, local) = api_request(
            &fixture,
            Method::GET,
            "/api/sessions?scope=host&host=local",
            Value::Null,
        )
        .await;
        assert_eq!(local_status, StatusCode::OK);
        assert_eq!(local["sessions"][0]["host"], "local");
        assert_eq!(local["remoteHosts"], json!(["remote:one", "remote:two"]));
        assert_eq!(local["unavailableHosts"], json!([]));
        assert_eq!(local["complete"], true);

        for uri in [
            "/api/sessions?scope=host&host=remote%3Aone",
            "/api/sessions/00000000-0000-0000-0000-000000000100?host=remote%3Aone",
            "/api/sessions/00000000-0000-0000-0000-000000000100/timeline?host=remote%3Aone",
            "/api/sessions/00000000-0000-0000-0000-000000000100/detail?host=remote%3Aone&key=x&version=y",
        ] {
            let (status, value) = api_request(&fixture, Method::GET, uri, Value::Null).await;
            assert_eq!(status, StatusCode::NOT_IMPLEMENTED, "{uri}: {value}");
            assert!(
                value["error"]
                    .as_str()
                    .unwrap()
                    .contains("经摘要核验的 Rust 远端助手")
            );
        }

        let (unknown_status, _) = api_request(
            &fixture,
            Method::GET,
            "/api/sessions?scope=host&host=unregistered",
            Value::Null,
        )
        .await;
        assert_eq!(unknown_status, StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn registered_ssh_host_routes_read_only_list_history_pages_and_details_by_saved_alias() {
        let fixture = api_fixture_with_remote(None);
        seed_managed_ssh_hosts(
            &fixture,
            json!([{"hostId":"remote:one","alias":"alice@build.example","displayName":"Build"}]),
        );
        seed_codex_history(&fixture, Uuid::from_u128(0x100));
        let thread = Uuid::from_u128(0x200);

        let (list_status, list) = api_request(
            &fixture,
            Method::GET,
            "/api/sessions?scope=host&host=remote%3Aone&source=cli",
            Value::Null,
        )
        .await;
        assert_eq!(list_status, StatusCode::OK, "{list}");
        assert_eq!(list["sessions"].as_array().unwrap().len(), 1);
        assert_eq!(list["sessions"][0]["id"], thread.to_string());
        assert_eq!(list["sessions"][0]["host"], "remote:one");
        assert_eq!(
            list["sessions"][0]["projectKey"],
            "remote:one|/remote/project"
        );
        assert_eq!(list["sessions"][0]["access"]["readOnly"], true);
        assert_eq!(list["sessions"][0]["access"]["canReconnect"], false);
        assert_eq!(list["sessions"][0]["access"]["canInterrupt"], false);
        assert_eq!(list["remoteHosts"], json!([]));

        let (history_status, history) = api_request(
            &fixture,
            Method::GET,
            &format!("/api/sessions/{thread}?host=remote%3Aone"),
            Value::Null,
        )
        .await;
        assert_eq!(history_status, StatusCode::OK, "{history}");
        assert_eq!(history["host"], "remote:one");
        assert_eq!(history["turns"][0]["messages"][0]["text"], "Remote reply");

        let (page_status, page) = api_request(
            &fixture,
            Method::GET,
            &format!("/api/sessions/{thread}/timeline?host=remote%3Aone&limit=5"),
            Value::Null,
        )
        .await;
        assert_eq!(page_status, StatusCode::OK, "{page}");
        assert_eq!(page["meta"]["host"], "remote:one");
        assert_eq!(page["rows"][0]["text"], "Remote reply");

        let (detail_status, detail) = api_request(
            &fixture,
            Method::GET,
            &format!("/api/sessions/{thread}/detail?host=remote%3Aone&key=remote-key&version=remote-version"),
            Value::Null,
        )
        .await;
        assert_eq!(detail_status, StatusCode::OK, "{detail}");
        assert_eq!(detail["text"], "Remote reply");

        let (observe_status, observation) = api_request(
            &fixture,
            Method::GET,
            &format!("/api/sessions/{thread}/observe?host=remote%3Aone"),
            Value::Null,
        )
        .await;
        assert_eq!(observe_status, StatusCode::OK, "{observation}");
        assert_eq!(observation["host"], "remote:one");
        assert_eq!(observation["loaded"], true);
        assert_eq!(observation["threadId"], thread.to_string());
        assert_eq!(observation["ownerVerified"], false);
        assert!(observation.get("proxyGeneration").is_none());
        assert_eq!(observation["access"]["readOnly"], true);
        assert_eq!(observation["access"]["canSend"], false);
        assert_eq!(
            *fixture.remote.as_ref().unwrap().aliases.lock().unwrap(),
            vec!["alice@build.example"; 5]
        );
        assert_eq!(
            *fixture
                .remote
                .as_ref()
                .unwrap()
                .library
                .calls
                .lock()
                .unwrap(),
            vec![
                "list",
                "history",
                "history_page",
                "history_detail",
                "observe"
            ]
        );

        let (unknown_status, _) = api_request(
            &fixture,
            Method::GET,
            "/api/sessions?scope=host&host=alice%40build.example",
            Value::Null,
        )
        .await;
        assert_eq!(unknown_status, StatusCode::BAD_REQUEST);
        assert_eq!(
            fixture
                .remote
                .as_ref()
                .unwrap()
                .aliases
                .lock()
                .unwrap()
                .len(),
            5
        );
    }

    #[tokio::test]
    async fn registered_wsl_target_routes_readonly_history_without_local_fallback() {
        let mut fixture = api_fixture(None);
        let target = fixture
            .service
            .wsl_targets
            .register("Ubuntu", "alice", "/home/alice/.codex", "Ubuntu dev")
            .unwrap();
        let factory = FakeRemoteFactory::new();
        Arc::get_mut(&mut fixture.service)
            .expect("WSL fixture service has a unique owner")
            .wsl_remote_library_factory = Some(Arc::new(factory.clone()));
        Arc::get_mut(&mut fixture.service)
            .expect("WSL fixture service has a unique owner")
            .wsl_remote_writer_factory = Some(Arc::new(factory.clone()));
        let host = target.id.replace(':', "%3A");
        let thread = Uuid::from_u128(0x200);

        let (list_status, list) = api_request(
            &fixture,
            Method::GET,
            &format!("/api/sessions?scope=host&host={host}&source=wsl"),
            Value::Null,
        )
        .await;
        assert_eq!(list_status, StatusCode::OK, "{list}");
        assert_eq!(list["sessions"][0]["host"], target.id);
        assert_eq!(list["sessions"][0]["runtime"], "wsl");
        assert_eq!(list["sessions"][0]["access"]["source"], "cli");
        assert_eq!(list["sessions"][0]["access"]["runtime"], "wsl");
        assert_eq!(list["sessions"][0]["access"]["readOnly"], false);
        assert_eq!(list["sessions"][0]["access"]["canReconnect"], false);
        assert_eq!(list["sessions"][0]["access"]["canInterrupt"], true);

        let (history_status, history) = api_request(
            &fixture,
            Method::GET,
            &format!("/api/sessions/{thread}?host={host}"),
            Value::Null,
        )
        .await;
        assert_eq!(history_status, StatusCode::OK, "{history}");
        assert_eq!(history["host"], target.id);
        assert_eq!(history["runtime"], "wsl");
        assert_eq!(history["access"]["canSend"], false);

        let (stop_status, stop) = api_request(
            &fixture,
            Method::POST,
            &format!("/api/sessions/{thread}/stop?host={host}"),
            json!({"expectedTurnId":"turn-1"}),
        )
        .await;
        assert_eq!(stop_status, StatusCode::OK, "{stop}");
        assert_eq!(stop["status"], "accepted");
        assert_eq!(
            *factory.writer_calls.lock().unwrap(),
            vec![(thread, "turn-1".into(), stop_receipt_id(thread, "turn-1"))]
        );

        let (unknown_status, _) = api_request(
            &fixture,
            Method::POST,
            &format!("/api/sessions/{thread}/stop?host=wsl%3A00000000000000000000000000000000"),
            json!({"expectedTurnId":"turn-2"}),
        )
        .await;
        assert_eq!(unknown_status, StatusCode::BAD_REQUEST);
        assert_eq!(factory.writer_calls.lock().unwrap().len(), 1);
        assert_eq!(
            *factory.library.calls.lock().unwrap(),
            vec!["list", "history"]
        );
    }

    #[tokio::test]
    async fn wsl_scan_lists_only_running_distributions_without_opening_a_target() {
        let fixture = api_fixture_with_wsl();
        fixture
            .wsl_inventory
            .set_result(Ok(vec!["Ubuntu".into(), "Debian".into()]));
        let (status, value) = api_request(
            &fixture,
            Method::POST,
            "/api/clients",
            json!({"action":"scan-wsl"}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{value}");
        assert_eq!(value["distributions"], json!(["Ubuntu", "Debian"]));
        assert_eq!(value["wslSupported"], true);
        assert_eq!(fixture.service.wsl_targets.list().unwrap(), Vec::new());
        assert!(
            fixture
                .remote
                .as_ref()
                .unwrap()
                .library
                .calls
                .lock()
                .unwrap()
                .is_empty()
        );
    }

    #[tokio::test]
    async fn wsl_scan_preserves_unknown_vs_successful_empty_inventory() {
        let fixture = api_fixture_with_wsl();
        fixture.wsl_inventory.set_result(Ok(Vec::new()));
        let (empty_status, empty) = api_request(
            &fixture,
            Method::POST,
            "/api/clients",
            json!({"action":"scan-wsl"}),
        )
        .await;
        assert_eq!(empty_status, StatusCode::OK, "{empty}");
        assert_eq!(empty["distributions"], json!([]));

        fixture
            .wsl_inventory
            .set_result(Err("injected inventory failure"));
        let (unknown_status, unknown) = api_request(
            &fixture,
            Method::POST,
            "/api/clients",
            json!({"action":"scan-wsl"}),
        )
        .await;
        assert_eq!(unknown_status, StatusCode::SERVICE_UNAVAILABLE, "{unknown}");
        assert!(unknown["distributions"].is_null());
    }

    #[tokio::test]
    async fn wsl_scan_and_registration_are_desktop_management_only() {
        let mut fixture = api_fixture_with_wsl();
        let target = fixture
            .service
            .wsl_targets
            .register("Ubuntu", "alice", "/home/alice/.codex", "Ubuntu dev")
            .unwrap();
        Arc::get_mut(&mut fixture.service)
            .expect("WSL fixture service has a unique owner")
            .local_management = false;
        let (list_status, list) =
            api_request(&fixture, Method::GET, "/api/clients", Value::Null).await;
        assert_eq!(list_status, StatusCode::OK);
        assert_eq!(list["wslSupported"], true);
        assert_eq!(list["wslManagementAvailable"], false);
        assert_eq!(list["clients"][0]["entries"][0]["manageEnabled"], false);
        assert_eq!(list["clients"][0]["entries"][1]["id"], target.id);
        assert_eq!(list["clients"][0]["entries"][1]["manageEnabled"], false);
        for body in [
            json!({"action":"scan-wsl"}),
            json!({
                "action":"register-wsl",
                "distribution":"Ubuntu",
                "user":"alice",
                "home":"/home/alice/.codex",
                "label":"Ubuntu"
            }),
        ] {
            let (status, _) = api_request(&fixture, Method::POST, "/api/clients", body).await;
            assert_eq!(status, StatusCode::FORBIDDEN);
        }
        assert_eq!(fixture.service.wsl_targets.list().unwrap().len(), 1);
        assert!(
            fixture
                .remote
                .as_ref()
                .unwrap()
                .library
                .calls
                .lock()
                .unwrap()
                .is_empty()
        );
    }

    #[tokio::test]
    async fn explicit_wsl_registration_verifies_the_exact_identity_before_saving() {
        let fixture = api_fixture_with_wsl();
        let (status, value) = api_request(
            &fixture,
            Method::POST,
            "/api/clients",
            json!({
                "action":"register-wsl",
                "distribution":"Ubuntu",
                "user":"alice",
                "home":"/home/alice/.codex",
                "label":"Ubuntu dev"
            }),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{value}");
        let target = fixture.service.wsl_targets.list().unwrap();
        assert_eq!(target.len(), 1);
        assert!(target[0].enabled);
        assert_eq!(target[0].distribution, "Ubuntu");
        assert_eq!(target[0].user, "alice");
        assert_eq!(target[0].codex_home, "/home/alice/.codex");
        assert_eq!(
            *fixture
                .remote
                .as_ref()
                .unwrap()
                .library
                .calls
                .lock()
                .unwrap(),
            vec!["list"]
        );
    }

    #[tokio::test]
    async fn failed_wsl_registration_never_persists_a_target() {
        let fixture = api_fixture_with_wsl();
        fixture
            .wsl_inventory
            .set_result(Err("injected inventory failure"));
        let body = json!({
            "action":"register-wsl",
            "distribution":"Ubuntu",
            "user":"alice",
            "home":"/home/alice/.codex",
            "label":"Ubuntu dev"
        });
        let (unknown_status, _) =
            api_request(&fixture, Method::POST, "/api/clients", body.clone()).await;
        assert_eq!(unknown_status, StatusCode::SERVICE_UNAVAILABLE);
        assert!(fixture.service.wsl_targets.list().unwrap().is_empty());

        fixture.wsl_inventory.set_result(Ok(vec!["Ubuntu".into()]));
        fixture
            .remote
            .as_ref()
            .unwrap()
            .library
            .unavailable
            .store(true, Ordering::Release);
        let (helper_status, _) = api_request(&fixture, Method::POST, "/api/clients", body).await;
        assert_eq!(helper_status, StatusCode::SERVICE_UNAVAILABLE);
        assert!(fixture.service.wsl_targets.list().unwrap().is_empty());
    }

    #[tokio::test]
    async fn local_codex_enablement_is_persisted_without_stopping_codex() {
        let fixture = api_fixture(None);
        let (disable_status, disabled) = api_request(
            &fixture,
            Method::POST,
            "/api/clients",
            json!({"provider":"codex","enabled":false,"quitDesktop":false}),
        )
        .await;
        assert_eq!(disable_status, StatusCode::OK, "{disabled}");
        assert_eq!(disabled["clients"][0]["enabled"], false);
        assert_eq!(disabled["clients"][0]["entries"][0]["enabled"], false);
        assert!(!fixture.service.directory.read().unwrap().codex_enabled);
        let (auth_status, auth) =
            api_request(&fixture, Method::GET, "/api/auth", Value::Null).await;
        assert_eq!(auth_status, StatusCode::OK);
        assert_eq!(auth["enabledClients"], json!([]));

        let (enable_status, enabled) = api_request(
            &fixture,
            Method::POST,
            "/api/clients",
            json!({"provider":"codex","enabled":true,"quitDesktop":false}),
        )
        .await;
        assert_eq!(enable_status, StatusCode::OK, "{enabled}");
        assert_eq!(enabled["clients"][0]["enabled"], true);
        assert!(fixture.service.directory.read().unwrap().codex_enabled);
    }

    #[tokio::test]
    async fn wsl_enable_revalidates_and_disable_preserves_registered_identity() {
        let fixture = api_fixture_with_wsl();
        let target = fixture
            .service
            .wsl_targets
            .register("Ubuntu", "alice", "/home/alice/.codex", "Ubuntu dev")
            .unwrap();
        fixture
            .service
            .wsl_targets
            .set_enabled(&target.id, false)
            .unwrap();
        let (enable_status, enabled) = api_request(
            &fixture,
            Method::POST,
            "/api/clients",
            json!({"provider":target.id,"enabled":true}),
        )
        .await;
        assert_eq!(enable_status, StatusCode::OK, "{enabled}");
        assert!(
            fixture
                .service
                .wsl_targets
                .get(&target.id)
                .unwrap()
                .unwrap()
                .enabled
        );
        assert_eq!(enabled["clients"][0]["entries"][0]["id"], "desktop");
        assert_eq!(enabled["clients"][0]["entries"][0]["manageEnabled"], true);
        assert_eq!(enabled["clients"][0]["entries"][1]["name"], "Ubuntu dev");
        assert_eq!(enabled["clients"][0]["entries"][1]["configured"], true);
        assert_eq!(enabled["clients"][0]["entries"][1]["selectable"], true);
        assert_eq!(
            *fixture
                .remote
                .as_ref()
                .unwrap()
                .library
                .calls
                .lock()
                .unwrap(),
            vec!["list"]
        );

        let (disable_status, disabled) = api_request(
            &fixture,
            Method::POST,
            "/api/clients",
            json!({"provider":target.id,"enabled":false,"quitDesktop":false}),
        )
        .await;
        assert_eq!(disable_status, StatusCode::OK, "{disabled}");
        assert!(
            fixture
                .service
                .wsl_targets
                .get(&target.id)
                .unwrap()
                .is_none()
        );
        assert_eq!(fixture.service.wsl_targets.list().unwrap()[0].id, target.id);
        assert_eq!(
            *fixture
                .remote
                .as_ref()
                .unwrap()
                .library
                .calls
                .lock()
                .unwrap(),
            vec!["list"]
        );
    }

    #[tokio::test]
    async fn failed_wsl_enable_leaves_target_disabled() {
        let fixture = api_fixture_with_wsl();
        let target = fixture
            .service
            .wsl_targets
            .register("Ubuntu", "alice", "/home/alice/.codex", "Ubuntu dev")
            .unwrap();
        fixture
            .service
            .wsl_targets
            .set_enabled(&target.id, false)
            .unwrap();
        fixture
            .wsl_inventory
            .set_result(Err("injected inventory failure"));
        let (status, _) = api_request(
            &fixture,
            Method::POST,
            "/api/clients",
            json!({"provider":target.id,"enabled":true}),
        )
        .await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert!(!fixture.service.wsl_targets.list().unwrap()[0].enabled);

        fixture.wsl_inventory.set_result(Ok(vec!["Ubuntu".into()]));
        fixture
            .remote
            .as_ref()
            .unwrap()
            .library
            .unavailable
            .store(true, Ordering::Release);
        let (status, _) = api_request(
            &fixture,
            Method::POST,
            "/api/clients",
            json!({"provider":target.id,"enabled":true}),
        )
        .await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert!(!fixture.service.wsl_targets.list().unwrap()[0].enabled);
    }

    #[tokio::test]
    async fn wsl_registration_rejects_on_non_windows_without_writing_targets() {
        let fixture = api_fixture(None);
        fixture
            .wsl_inventory
            .supported
            .store(false, Ordering::Release);
        let (status, _) = api_request(
            &fixture,
            Method::POST,
            "/api/clients",
            json!({
                "action":"register-wsl",
                "distribution":"Ubuntu",
                "user":"alice",
                "home":"/home/alice/.codex",
                "label":"Ubuntu"
            }),
        )
        .await;
        assert_eq!(status, StatusCode::NOT_IMPLEMENTED);
        assert!(fixture.service.wsl_targets.list().unwrap().is_empty());
    }

    #[tokio::test]
    async fn registered_ssh_observation_failure_never_falls_back_to_local_thread() {
        let fixture = api_fixture_with_remote(None);
        seed_managed_ssh_hosts(
            &fixture,
            json!([{"hostId":"remote:one","alias":"alice@build.example"}]),
        );
        fixture
            .remote
            .as_ref()
            .unwrap()
            .library
            .unavailable
            .store(true, Ordering::Release);
        let thread = Uuid::from_u128(0x200);
        let (status, value) = api_request(
            &fixture,
            Method::GET,
            &format!("/api/sessions/{thread}/observe?host=remote%3Aone"),
            Value::Null,
        )
        .await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{value}");
        assert!(value["error"].as_str().unwrap().contains("不会切换到本机"));
        assert_eq!(
            *fixture.remote.as_ref().unwrap().aliases.lock().unwrap(),
            vec!["alice@build.example"]
        );
    }

    #[tokio::test]
    async fn registered_ssh_host_events_stream_readonly_changes_and_re_resolve_alias() {
        let fixture = api_fixture_with_remote(None);
        seed_managed_ssh_hosts(
            &fixture,
            json!([{"hostId":"remote:one","alias":"alice@build.example"}]),
        );
        let thread = Uuid::from_u128(0x200);
        let response = router(fixture.service.clone())
            .oneshot(
                Request::builder()
                    .method(Method::GET)
                    .uri(format!("/api/sessions/{thread}/events?host=remote%3Aone"))
                    .header("host", "127.0.0.1:18765")
                    .header("cookie", &fixture.cookie)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers()[header::CONTENT_TYPE],
            "text/event-stream"
        );
        let mut body = response.into_body().into_data_stream();
        let first = tokio::time::timeout(Duration::from_secs(2), body.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        let first = String::from_utf8_lossy(&first);
        assert!(first.contains("event: state"));
        assert!(first.contains("\"host\":\"remote:one\""));
        assert!(first.contains("\"readOnly\":true"));
        assert!(first.contains("\"canReconnect\":false"));
        assert!(first.contains("Remote reply"));

        *fixture
            .remote
            .as_ref()
            .unwrap()
            .library
            .history_text
            .lock()
            .unwrap() = "Updated remote reply".into();
        replace_managed_ssh_hosts(
            &fixture,
            json!([{"hostId":"remote:one","alias":"backup@build.example"}]),
        );
        let second = tokio::time::timeout(Duration::from_secs(6), body.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        let second = String::from_utf8_lossy(&second);
        assert!(second.contains("event: state"));
        assert!(second.contains("Updated remote reply"));
        assert_eq!(
            *fixture.remote.as_ref().unwrap().aliases.lock().unwrap(),
            vec!["alice@build.example", "backup@build.example"]
        );
        assert_eq!(fixture.service.remote_slots.available_permits(), 4);

        let mut headers = HeaderMap::new();
        headers.insert(
            header::COOKIE,
            header::HeaderValue::from_str(&fixture.cookie).unwrap(),
        );
        fixture.service.auth.logout(&headers).unwrap();
        let logout = tokio::time::timeout(Duration::from_secs(6), body.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert!(String::from_utf8_lossy(&logout).contains("event: logout"));
        assert_eq!(fixture.service.remote_slots.available_permits(), 4);
        fixture.service.shutdown.cancel();
    }

    #[tokio::test]
    async fn registered_ssh_host_events_stop_polling_after_client_disconnect() {
        let fixture = api_fixture_with_remote(None);
        seed_managed_ssh_hosts(
            &fixture,
            json!([{"hostId":"remote:one","alias":"alice@build.example"}]),
        );
        let thread = Uuid::from_u128(0x200);
        let response = router(fixture.service.clone())
            .oneshot(
                Request::builder()
                    .method(Method::GET)
                    .uri(format!("/api/sessions/{thread}/events?host=remote%3Aone"))
                    .header("host", "127.0.0.1:18765")
                    .header("cookie", &fixture.cookie)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let mut body = response.into_body().into_data_stream();
        let first = tokio::time::timeout(Duration::from_secs(2), body.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert!(String::from_utf8_lossy(&first).contains("event: state"));
        drop(body);

        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(fixture.service.remote_slots.available_permits(), 4);
        tokio::time::sleep(Duration::from_secs(4)).await;
        assert_eq!(
            *fixture
                .remote
                .as_ref()
                .unwrap()
                .library
                .calls
                .lock()
                .unwrap(),
            vec!["history"]
        );
        assert_eq!(
            *fixture.remote.as_ref().unwrap().aliases.lock().unwrap(),
            vec!["alice@build.example"]
        );
        fixture.service.shutdown.cancel();
    }

    #[tokio::test]
    async fn registered_ssh_host_model_catalog_preserves_magpie_routes_and_uses_saved_alias() {
        let fixture = api_fixture_with_remote(None);
        seed_managed_ssh_hosts(
            &fixture,
            json!([{"hostId":"remote:one","alias":"alice@build.example"}]),
        );
        let thread = Uuid::from_u128(0x200);

        let (status, catalog) = api_request(
            &fixture,
            Method::GET,
            &format!("/api/sessions/{thread}/catalog?kind=models&host=remote%3Aone"),
            Value::Null,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{catalog}");
        assert_eq!(catalog["kind"], "models");
        assert_eq!(catalog["modelSource"], "magpie");
        assert_eq!(catalog["models"][0]["id"], "xmy:日卡/deepseek-v4.1-flash");
        assert_eq!(catalog["currentModel"], "xmy:日卡/deepseek-v4.1-flash");
        assert_eq!(*fixture.catalog.calls.lock().unwrap(), Vec::<Uuid>::new());
        assert_eq!(
            *fixture.remote.as_ref().unwrap().aliases.lock().unwrap(),
            vec!["alice@build.example"]
        );
        assert_eq!(
            *fixture
                .remote
                .as_ref()
                .unwrap()
                .library
                .calls
                .lock()
                .unwrap(),
            vec!["model_catalog"]
        );

        let (invalid_scope, _) = api_request(
            &fixture,
            Method::GET,
            &format!("/api/sessions/{thread}/catalog?kind=skills&host=remote%3Aone"),
            Value::Null,
        )
        .await;
        assert_eq!(invalid_scope, StatusCode::BAD_REQUEST);
        assert_eq!(
            fixture
                .remote
                .as_ref()
                .unwrap()
                .aliases
                .lock()
                .unwrap()
                .len(),
            1
        );

        let (unknown_host, _) = api_request(
            &fixture,
            Method::GET,
            &format!("/api/sessions/{thread}/catalog?kind=models&host=remote%3Amissing"),
            Value::Null,
        )
        .await;
        assert_eq!(unknown_host, StatusCode::BAD_REQUEST);
        assert_eq!(
            fixture
                .remote
                .as_ref()
                .unwrap()
                .aliases
                .lock()
                .unwrap()
                .len(),
            1
        );

        fixture
            .remote
            .as_ref()
            .unwrap()
            .library
            .unavailable
            .store(true, Ordering::Release);
        let (unavailable, value) = api_request(
            &fixture,
            Method::GET,
            &format!("/api/sessions/{thread}/catalog?kind=models&host=remote%3Aone"),
            Value::Null,
        )
        .await;
        assert_eq!(unavailable, StatusCode::SERVICE_UNAVAILABLE, "{value}");
        assert!(
            value["error"]
                .as_str()
                .unwrap()
                .contains("不会切换模型提供方")
        );
        assert_eq!(*fixture.catalog.calls.lock().unwrap(), Vec::<Uuid>::new());
        assert_eq!(
            *fixture
                .remote
                .as_ref()
                .unwrap()
                .library
                .calls
                .lock()
                .unwrap(),
            vec!["model_catalog", "model_catalog"]
        );
    }

    #[tokio::test]
    async fn remote_library_errors_never_fall_back_to_local_codex_data() {
        let fixture = api_fixture_with_remote(None);
        seed_managed_ssh_hosts(
            &fixture,
            json!([{"hostId":"remote:one","alias":"alice@build.example"}]),
        );
        seed_codex_history(&fixture, Uuid::from_u128(0x100));
        fixture
            .remote
            .as_ref()
            .unwrap()
            .library
            .unavailable
            .store(true, Ordering::Release);

        let (status, value) = api_request(
            &fixture,
            Method::GET,
            "/api/sessions?scope=host&host=remote%3Aone",
            Value::Null,
        )
        .await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{value}");
        assert_eq!(value["sessions"], Value::Null);
        assert_eq!(
            *fixture
                .remote
                .as_ref()
                .unwrap()
                .library
                .calls
                .lock()
                .unwrap(),
            vec!["list"]
        );
    }

    #[tokio::test]
    async fn broken_remote_host_registry_does_not_hide_local_sessions() {
        let fixture = api_fixture(None);
        seed_codex_history(&fixture, Uuid::from_u128(0x100));
        std::fs::write(
            fixture
                .service
                .profile
                .codex_home
                .join(".codex-global-state.sqlite"),
            b"not sqlite",
        )
        .unwrap();

        let (status, value) = api_request(
            &fixture,
            Method::GET,
            "/api/sessions?scope=host&host=local",
            Value::Null,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(value["sessions"].as_array().unwrap().len(), 1);
        assert_eq!(value["complete"], false);
        assert_eq!(value["unavailableHosts"][0]["host"], "local");
    }

    #[tokio::test]
    async fn concurrent_creation_is_bounded_and_rejected_without_queueing() {
        let fixture = api_fixture(None);
        fixture.fake.state.lock().unwrap().launch_delay_ms = 150;
        let first_body = json!({"id":Uuid::new_v4(),"project":"local|independent","title":"first"});
        let second_body =
            json!({"id":Uuid::new_v4(),"project":"local|independent","title":"second"});
        let first = api_request(&fixture, Method::POST, "/api/sessions", first_body);
        let second = api_request(&fixture, Method::POST, "/api/sessions", second_body);
        let (first, second) = tokio::join!(first, second);
        assert_eq!(first.0, StatusCode::OK);
        assert_eq!(second.0, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(fixture.fake.state.lock().unwrap().launches, 1);
    }

    #[tokio::test]
    async fn claude_cli_routes_are_read_only_and_separate_from_codex_sessions() {
        let fixture = api_fixture(None);
        let unauthenticated = router(fixture.service.clone())
            .oneshot(
                Request::builder()
                    .uri("/api/desktop-sessions/claude/list")
                    .header("host", "127.0.0.1:18765")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(unauthenticated.status(), StatusCode::UNAUTHORIZED);

        let project = fixture
            .service
            .claude
            .profile_dir()
            .join("projects/fixture");
        std::fs::create_dir_all(&project).unwrap();
        let native_id = Uuid::new_v4();
        let path = project.join(format!("{native_id}.jsonl"));
        std::fs::write(
            path,
            format!(
                "{}\n{}\n",
                json!({
                    "type":"user","uuid":"u1","cwd":"C:/repo",
                    "message":{"role":"user","content":"hello"}
                }),
                json!({
                    "type":"assistant","uuid":"a1","cwd":"C:/repo",
                    "message":{"role":"assistant","model":"claude-test","content":"world"}
                }),
            ),
        )
        .unwrap();

        let (list_status, list) = api_request(
            &fixture,
            Method::GET,
            "/api/desktop-sessions/claude/list",
            Value::Null,
        )
        .await;
        assert_eq!(list_status, StatusCode::OK, "{list}");
        assert_eq!(list["readOnly"], true);
        assert_eq!(list["sessions"][0]["provider"], "claude");
        assert_eq!(list["sessions"][0]["backend"], "cli");
        let session_id = list["sessions"][0]["id"].as_str().unwrap();
        assert!(session_id.starts_with("claude:fixture:"));

        let (unsupported_status, _) = api_request(
            &fixture,
            Method::GET,
            "/api/desktop-sessions/claude/list?entry=claude%3Aother-profile",
            Value::Null,
        )
        .await;
        assert_eq!(unsupported_status, StatusCode::NOT_IMPLEMENTED);

        let endpoint =
            format!("/api/desktop-sessions/claude/detail?sessionId={session_id}&historyLimit=1");
        let (detail_status, detail) =
            api_request(&fixture, Method::GET, &endpoint, Value::Null).await;
        assert_eq!(detail_status, StatusCode::OK, "{detail}");
        assert_eq!(detail["readOnly"], true);
        assert_eq!(detail["session"]["id"], session_id);
        assert_eq!(detail["messages"].as_array().unwrap().len(), 1);
        assert_eq!(detail["capabilities"]["send"], false);

        let (clients_status, clients) =
            api_request(&fixture, Method::GET, "/api/clients", Value::Null).await;
        assert_eq!(clients_status, StatusCode::OK, "{clients}");
        let claude_client = clients["clients"]
            .as_array()
            .unwrap()
            .iter()
            .find(|client| client["id"] == "claude")
            .expect("Claude client inventory entry");
        assert_eq!(claude_client["historyAvailable"], true);
        assert_eq!(claude_client["manageEnabled"], false);

        seed_codex_history(&fixture, Uuid::from_u128(0x100));
        let (codex_status, codex) =
            api_request(&fixture, Method::GET, "/api/sessions", Value::Null).await;
        assert_eq!(codex_status, StatusCode::OK, "{codex}");
        assert!(
            !codex["sessions"]
                .as_array()
                .unwrap()
                .iter()
                .any(|session| session["id"] == session_id)
        );
    }

    async fn raw_request(
        fixture: &ApiFixture,
        method: Method,
        uri: &str,
        extra_headers: &[(&str, &str)],
        authenticated: bool,
    ) -> (StatusCode, HeaderMap, Bytes) {
        let mut builder = Request::builder().method(method).uri(uri);
        let mut has_host = false;
        for &(key, value) in extra_headers {
            if key.eq_ignore_ascii_case("host") {
                has_host = true;
            }
            builder = builder.header(key, value);
        }
        if !has_host {
            builder = builder.header("host", "127.0.0.1:18765");
        }
        if authenticated {
            builder = builder.header("cookie", &fixture.cookie);
        }
        let response = router(fixture.service.clone())
            .oneshot(builder.body(Body::empty()).unwrap())
            .await
            .unwrap();
        let status = response.status();
        let headers = response.headers().clone();
        let bytes = to_bytes(response.into_body(), 4 * 1024 * 1024)
            .await
            .unwrap();
        (status, headers, bytes)
    }

    fn extract_meta_nonce(html: &[u8]) -> String {
        let needle = b"<meta name=\"bridge-style-nonce\" content=\"";
        let start = html
            .windows(needle.len())
            .position(|window| window == needle)
            .expect("bridge-style-nonce meta tag")
            + needle.len();
        let end = html[start..]
            .iter()
            .position(|&byte| byte == b'"')
            .expect("closing nonce quote")
            + start;
        String::from_utf8(html[start..end].to_vec()).unwrap()
    }

    #[tokio::test]
    async fn homepage_injects_fresh_style_nonce_matching_csp_and_forces_no_store() {
        let fixture = api_fixture(None);
        let (status_one, headers_one, body_one) =
            raw_request(&fixture, Method::GET, "/", &[], false).await;
        let (status_two, headers_two, body_two) =
            raw_request(&fixture, Method::GET, "/", &[], false).await;
        assert_eq!(status_one, StatusCode::OK);
        assert_eq!(status_two, StatusCode::OK);
        assert_eq!(headers_one[header::CACHE_CONTROL], "no-store");
        assert_eq!(headers_one[header::X_FRAME_OPTIONS], "DENY");
        assert_eq!(headers_one[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
        assert_eq!(headers_one[header::REFERRER_POLICY], "no-referrer");
        assert_eq!(
            headers_one["permissions-policy"],
            "camera=(), microphone=(), geolocation=()"
        );

        let nonce_one = extract_meta_nonce(&body_one);
        let nonce_two = extract_meta_nonce(&body_two);
        assert_eq!(nonce_one.len(), 32);
        assert!(
            nonce_one
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        );
        assert_ne!(nonce_one, nonce_two);

        let csp_one = headers_one[header::CONTENT_SECURITY_POLICY]
            .to_str()
            .unwrap();
        let csp_two = headers_two[header::CONTENT_SECURITY_POLICY]
            .to_str()
            .unwrap();
        assert!(csp_one.contains(&format!("style-src 'self' 'nonce-{nonce_one}';")));
        assert!(csp_two.contains(&format!("style-src 'self' 'nonce-{nonce_two}';")));
        assert!(!csp_one.contains("script-src 'unsafe-inline'"));
        assert!(csp_one.contains("style-src-attr 'unsafe-inline'"));
        assert!(csp_one.contains("http://127.0.0.1:18765/html-preview-shell"));
        assert!(csp_one.contains("http://127.0.0.1:18765/mermaid-render-shell"));
        assert!(csp_one.contains("http://127.0.0.1:18765/visualize-shell"));

        let catalog = assets::StaticCatalog::embedded();
        let style_v = catalog.current_version("/style.css").unwrap();
        let manifest_v = catalog.current_version("/manifest.webmanifest").unwrap();
        let html_str = std::str::from_utf8(&body_one).unwrap();
        assert!(html_str.contains(&format!("/style.css?v={style_v}")));
        assert!(html_str.contains(&format!("/manifest.webmanifest?v={manifest_v}")));

        let (m_status, m_headers, m_body) = raw_request(
            &fixture,
            Method::GET,
            &format!("/manifest.webmanifest?v={manifest_v}"),
            &[],
            false,
        )
        .await;
        assert_eq!(m_status, StatusCode::OK);
        assert_eq!(
            m_headers[header::CACHE_CONTROL],
            "public, max-age=31536000, immutable"
        );
        let icon_192_v = catalog.current_version("/icon-192.png").unwrap();
        assert!(
            std::str::from_utf8(&m_body)
                .unwrap()
                .contains(&format!("/icon-192.png?v={icon_192_v}"))
        );

        let (idx_status, _, _) =
            raw_request(&fixture, Method::GET, "/index.html", &[], false).await;
        assert_eq!(idx_status, StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn static_cache_validators_immutable_queries_retry_keys_and_api_no_store() {
        let fixture = api_fixture(None);
        let catalog = assets::StaticCatalog::embedded();
        let app_entry = catalog.get("/app.js").unwrap();
        let digest = &app_entry.digest;
        let versioned = format!("/app.js?v={digest}");

        let (status, headers, body) =
            raw_request(&fixture, Method::GET, &versioned, &[], false).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body.as_ref(), app_entry.bytes.as_slice());
        assert_eq!(
            headers[header::CACHE_CONTROL],
            "public, max-age=31536000, immutable"
        );
        assert_eq!(headers[header::VARY], "Accept-Encoding");
        assert_eq!(headers[header::ETAG], app_entry.etag.as_str());

        for non_immutable in [
            "/app.js".to_owned(),
            "/app.js?v=stale".to_owned(),
            format!("{versioned}&v={digest}"),
            format!("{versioned}&other=x"),
            format!("{versioned}&other="),
            format!("/app.js?v=&v={digest}"),
            format!("/app.js?bridge-v={digest}"),
        ] {
            let (s, h, b) = raw_request(&fixture, Method::GET, &non_immutable, &[], false).await;
            assert_eq!(s, StatusCode::OK, "{non_immutable}");
            assert_eq!(h[header::CACHE_CONTROL], "no-cache", "{non_immutable}");
            assert_eq!(b.as_ref(), app_entry.bytes.as_slice(), "{non_immutable}");
        }

        for attempt in [2, 3] {
            let retry_uri = format!("{versioned}&bridge_retry=fixture-{attempt}");
            let (r_status, r_headers, r_body) =
                raw_request(&fixture, Method::GET, &retry_uri, &[], false).await;
            assert_eq!(r_status, StatusCode::OK);
            assert_eq!(r_body, body);
            assert_eq!(r_headers[header::ETAG], headers[header::ETAG]);
            assert_eq!(
                r_headers[header::CONTENT_TYPE],
                headers[header::CONTENT_TYPE]
            );
            assert_eq!(
                r_headers[header::CONTENT_SECURITY_POLICY],
                headers[header::CONTENT_SECURITY_POLICY]
            );
            assert_eq!(r_headers[header::CACHE_CONTROL], "no-cache");
        }

        let etag = headers[header::ETAG].to_str().unwrap().to_owned();
        let weak = format!("W/{etag}");
        let multi = format!("\"nope\", W/{etag}");
        for validator in [etag.as_str(), weak.as_str(), multi.as_str(), "*"] {
            let (c_status, c_headers, c_body) = raw_request(
                &fixture,
                Method::GET,
                &versioned,
                &[("if-none-match", validator)],
                false,
            )
            .await;
            assert_eq!(c_status, StatusCode::NOT_MODIFIED, "{validator}");
            assert!(c_body.is_empty(), "{validator}");
            assert!(
                !c_headers.contains_key(header::CONTENT_LENGTH),
                "{validator}: {:?}",
                c_headers.get(header::CONTENT_LENGTH)
            );
            assert_eq!(
                c_headers[header::CACHE_CONTROL],
                "public, max-age=31536000, immutable",
                "{validator}"
            );
            assert_eq!(c_headers[header::ETAG], etag.as_str(), "{validator}");
        }

        let (bad_host, _, _) = raw_request(
            &fixture,
            Method::GET,
            &versioned,
            &[("host", "attacker.example")],
            false,
        )
        .await;
        assert_eq!(bad_host, StatusCode::FORBIDDEN);

        let (auth_status, auth_headers, _) =
            raw_request(&fixture, Method::GET, "/api/auth", &[], false).await;
        assert_eq!(auth_status, StatusCode::OK);
        assert_eq!(auth_headers[header::CACHE_CONTROL], "no-store");
    }

    #[tokio::test]
    async fn sandboxed_shells_require_authentication_forbid_queries_and_enforce_isolated_csps() {
        let fixture = api_fixture(None);

        for shell in [
            assets::VISUALIZE_SHELL_PATH,
            assets::MERMAID_SHELL_PATH,
            assets::HTML_PREVIEW_SHELL_PATH,
        ] {
            let (unauth, _, _) = raw_request(&fixture, Method::GET, shell, &[], false).await;
            assert_eq!(unauth, StatusCode::UNAUTHORIZED, "{shell}");

            let (with_query, _, _) = raw_request(
                &fixture,
                Method::GET,
                &format!("{shell}?text=injected"),
                &[],
                true,
            )
            .await;
            assert_eq!(with_query, StatusCode::METHOD_NOT_ALLOWED, "{shell}");
        }

        let (v_status, v_headers, v_body) = raw_request(
            &fixture,
            Method::GET,
            assets::VISUALIZE_SHELL_PATH,
            &[],
            true,
        )
        .await;
        assert_eq!(v_status, StatusCode::OK);
        assert_eq!(v_headers[header::CACHE_CONTROL], "no-store");
        assert_eq!(v_headers[header::X_FRAME_OPTIONS], "SAMEORIGIN");
        assert_eq!(
            v_headers[header::CONTENT_SECURITY_POLICY],
            assets::VISUALIZE_SHELL_CSP
        );
        assert_eq!(v_body.as_ref(), assets::embedded_visualize_shell_bytes());

        let (m_status, m_headers, m_body) =
            raw_request(&fixture, Method::GET, assets::MERMAID_SHELL_PATH, &[], true).await;
        assert_eq!(m_status, StatusCode::OK);
        assert_eq!(m_headers[header::CACHE_CONTROL], "no-store");
        assert_eq!(m_headers[header::X_FRAME_OPTIONS], "SAMEORIGIN");
        assert_eq!(
            m_headers[header::CONTENT_SECURITY_POLICY],
            assets::mermaid_shell_csp("http://127.0.0.1:18765").as_str()
        );
        assert_eq!(m_body.as_ref(), assets::embedded_mermaid_shell_bytes());

        let (h_status, h_headers, h_body) = raw_request(
            &fixture,
            Method::GET,
            assets::HTML_PREVIEW_SHELL_PATH,
            &[],
            true,
        )
        .await;
        assert_eq!(h_status, StatusCode::OK);
        assert_eq!(h_headers[header::CACHE_CONTROL], "no-store");
        assert_eq!(h_headers[header::X_FRAME_OPTIONS], "SAMEORIGIN");
        assert_eq!(
            h_headers[header::CONTENT_SECURITY_POLICY],
            assets::HTML_PREVIEW_SHELL_CSP
        );
        assert_eq!(h_body.as_ref(), assets::embedded_html_preview_shell_bytes());

        let opaque_script_headers = [
            ("sec-fetch-site", "cross-site"),
            ("sec-fetch-dest", "script"),
            ("sec-fetch-mode", "no-cors"),
        ];
        for allowed_script in ["/vendor/mermaid/mermaid.min.js", "/mermaid-render-frame.js"] {
            let (s, _, b) = raw_request(
                &fixture,
                Method::GET,
                allowed_script,
                &opaque_script_headers,
                false,
            )
            .await;
            assert_eq!(s, StatusCode::OK, "{allowed_script}");
            assert!(!b.is_empty(), "{allowed_script}");
        }
        for blocked_path in ["/app.js", "/api/auth", assets::MERMAID_SHELL_PATH] {
            let (s, _, _) = raw_request(
                &fixture,
                Method::GET,
                blocked_path,
                &opaque_script_headers,
                true,
            )
            .await;
            assert_eq!(s, StatusCode::FORBIDDEN, "{blocked_path}");
        }
        let (bad_dest, _, _) = raw_request(
            &fixture,
            Method::GET,
            "/mermaid-render-frame.js",
            &[
                ("sec-fetch-site", "cross-site"),
                ("sec-fetch-dest", "image"),
                ("sec-fetch-mode", "no-cors"),
            ],
            false,
        )
        .await;
        assert_eq!(bad_dest, StatusCode::FORBIDDEN);

        let (nav_status, _, _) = raw_request(
            &fixture,
            Method::GET,
            "/",
            &[
                ("sec-fetch-site", "cross-site"),
                ("sec-fetch-mode", "navigate"),
                ("sec-fetch-dest", "document"),
            ],
            false,
        )
        .await;
        assert_eq!(nav_status, StatusCode::OK);
    }
}
