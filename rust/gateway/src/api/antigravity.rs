//! Saved history and explicit, locally scoped native reads.
mod control;
use super::{
    Gateway, Shared, error,
    local_history::{self, ImageQuery, access, image_response},
};
use anyhow::Result;
use axum::{
    Json,
    extract::{Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use bridge_providers::antigravity::{AccountSources, Store};
pub(crate) use control::Controls;
pub(super) use control::attachments;
pub(super) use control::side_chat;
pub(super) use control::{access_options, set_access};
pub(super) use control::{compact, decorate, queue_action, respond, resume, send, settings, stop};
pub(crate) use control::{hook, hook_result};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use uuid::Uuid;

pub(crate) type History = local_history::History<Store>;
pub(crate) type Images = local_history::Images<bridge_providers::antigravity::ImageSource>;
pub(crate) enum Failure {
    Disabled,
    Unavailable,
    NativeUnavailable,
    Missing,
}

impl local_history::LocalStore for Store {
    type Error = Failure;
    fn home(home: &Path) -> PathBuf {
        home.to_path_buf()
    }
    fn open(home: &Path, _: &str) -> Result<Self> {
        Ok(Self::new(home))
    }
    fn configured(home: &Path) -> bool {
        Self::new(home).configured()
    }
    fn identity(home: &Path) -> Result<String> {
        Self::new(home).identity()
    }
    fn validate(&self) -> Result<()> {
        self.list()?;
        Ok(())
    }
    fn save(profile: &mut bridge_storage::Profile, identity: Option<String>) {
        profile.antigravity_history_identity = identity;
    }
    fn denied() -> Failure {
        Failure::Disabled
    }
    fn unavailable() -> Failure {
        Failure::Unavailable
    }
}

pub(crate) fn valid_id(id: &str) -> bool {
    id.len() == 36
        && Uuid::parse_str(id)
            .is_ok_and(|uuid| uuid.get_version_num() == 5 && uuid.to_string() == id)
}

pub(crate) fn disabled() -> Response {
    error(
        StatusCode::FORBIDDEN,
        "Antigravity 本机历史未启用或配置已变化",
    )
}

pub(super) fn unavailable(failure: Failure) -> Response {
    match failure {
        Failure::Disabled => disabled(),
        Failure::NativeUnavailable => error(
            StatusCode::SERVICE_UNAVAILABLE,
            "无法核验当前来源的 Antigravity 原生服务",
        ),
        Failure::Missing => error(StatusCode::NOT_FOUND, "找不到本机 Antigravity 聊天或项目"),
        Failure::Unavailable => error(
            StatusCode::SERVICE_UNAVAILABLE,
            "暂时无法读取 Antigravity 本机历史",
        ),
    }
}

pub(super) fn client(service: &Gateway) -> Value {
    let enabled = service.antigravity.current().is_some();
    json!({"id":"antigravity","name":"Antigravity","enabled":enabled,
        "configured":service.antigravity.configured(),"selectable":true,
        "capabilities":{"accounts":enabled && service.local_management},
        "manageEnabled":service.local_management,"connected":false,"readOnly":true,"running":false,
        "historyAvailable":enabled,"connectionState":if enabled {"history-only"} else {"disabled"}})
}

struct Accounts {
    login: String,
    generation: Uuid,
    sources: AccountSources,
}

pub(super) async fn account_panel(
    service: &Gateway,
    login: String,
    models: Option<bool>,
) -> Response {
    let Some(entry) = service.antigravity.current() else {
        return disabled();
    };
    let Ok(mut cache) = service
        .antigravity_controls
        .accounts
        .clone()
        .try_lock_owned()
    else {
        return error(
            StatusCode::TOO_MANY_REQUESTS,
            "正在读取 Antigravity 账号，请稍后重试",
        );
    };
    let generation = entry.generation;
    let result = service
        .antigravity
        .read(generation, move |store| {
            if cache
                .as_ref()
                .is_some_and(|c| c.login != login || c.generation != generation)
            {
                *cache = None;
            }
            let accounts = cache.get_or_insert_with(|| Accounts {
                login,
                generation,
                sources: Default::default(),
            });
            accounts
                .sources
                .registered(&store, models, &entry.identity)
                .map_err(|_| Failure::NativeUnavailable)
        })
        .await;
    if !service.antigravity.active(generation) {
        return disabled();
    }
    match result {
        Ok(value) => Json(value).into_response(),
        Err(reason) => unavailable(reason),
    }
}

pub(super) async fn list(
    State(service): State<Shared>,
    Query(query): Query<super::DesktopListQuery>,
) -> Response {
    if query.entry.is_some_and(|entry| !entry.is_empty()) {
        return error(StatusCode::BAD_REQUEST, "Antigravity 入口无效");
    }
    let Some(entry) = service.antigravity.current() else {
        return disabled();
    };
    match service
        .antigravity
        .read(entry.generation, |store| {
            store.list().map_err(|_| Failure::Unavailable)
        })
        .await
    {
        Ok(mut sessions) => {
            let scope = super::pins::scope(super::pins::Provider::Antigravity, &entry.identity);
            if let Err(response) = super::pins::decorate(&service, scope, &mut sessions).await {
                return response;
            }
            if !service.antigravity.active(entry.generation) {
                return disabled();
            }
            for session in &mut sessions {
                session["access"] = access();
            }
            Json(json!({"sessions":sessions,"connected":false,"readOnly":true,"capabilities":{"create":false}})).into_response()
        }
        Err(reason) => unavailable(reason),
    }
}

pub(super) async fn page(
    service: &Gateway,
    login: &str,
    generation: Uuid,
    id: String,
    before: Option<String>,
    limit: usize,
) -> Result<bridge_providers::antigravity::Page, Response> {
    let session = id.clone();
    let side = service.antigravity_controls.side(generation, login, &id);
    let mut page = service
        .antigravity
        .read(generation, move |store| {
            store
                .with_side_chat(side)
                .page(&session, before.as_deref(), limit)
                .map_err(|_| Failure::Missing)
        })
        .await
        .map_err(unavailable)?;
    page.session["access"] = access();
    control::apply_completion(service, generation, login, &id, &mut page).await;
    service
        .antigravity_images
        .remember(generation, &id, std::mem::take(&mut page.images));
    Ok(page)
}

pub(super) async fn image(
    State(service): State<Shared>,
    axum::Extension(super::TransferOwner(login)): axum::Extension<super::TransferOwner>,
    axum::extract::Path(id): axum::extract::Path<String>,
    Query(query): Query<ImageQuery>,
) -> Response {
    if !query.valid(&id) || !valid_id(&query.session_id) {
        return error(StatusCode::BAD_REQUEST, "Antigravity 图片参数无效");
    }
    let Some(entry) = service.antigravity.current() else {
        return disabled();
    };
    let Some(source) = service
        .antigravity_images
        .get(entry.generation, &query.session_id, &id)
    else {
        return error(StatusCode::NOT_FOUND, "请重新加载聊天中的图片");
    };
    let allow_project = service.local_management;
    let side = service
        .antigravity_controls
        .side(entry.generation, &login, &query.session_id);
    let result = service
        .antigravity
        .read(entry.generation, move |store| {
            store
                .with_side_chat(side)
                .history_image(&query.session_id, &id, &source, allow_project)
                .map_err(|_| Failure::Missing)
        })
        .await;
    match result {
        Ok((mime, bytes)) => image_response(&mime, bytes, query.download.is_some()),
        Err(reason) => unavailable(reason),
    }
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct CatalogQuery {
    session_id: String,
    section: Option<String>,
    entry: Option<String>,
    #[serde(default, rename = "refresh")]
    _refresh: bool,
}

pub(super) async fn catalog(
    State(service): State<Shared>,
    headers: axum::http::HeaderMap,
    Query(query): Query<CatalogQuery>,
) -> Response {
    if !valid_id(&query.session_id)
        || !matches!(
            query.section.as_deref(),
            None | Some("models" | "commands" | "all")
        )
        || query.entry.is_some_and(|entry| !entry.is_empty())
    {
        return error(StatusCode::BAD_REQUEST, "Antigravity 模型目录参数无效");
    }
    let Some(entry) = service
        .antigravity
        .current()
        .filter(|_| service.local_management)
    else {
        return disabled();
    };
    if query.section.as_deref() != Some("models") {
        return control::command_catalog(&service, &headers, entry.generation, &query.session_id)
            .await;
    }
    let Some(login) = service.auth.session_owner(&headers) else {
        return disabled();
    };
    let side = service
        .antigravity_controls
        .side(entry.generation, &login, &query.session_id);
    let session = control::discover(&service, entry.generation, &login, &query.session_id).await;
    let session = match session {
        Ok(session) => session,
        Err(reason) => return unavailable(reason),
    };
    let Ok(value) = session.catalog().await else {
        return unavailable(Failure::NativeUnavailable);
    };
    match service
        .antigravity
        .read(entry.generation, move |store| {
            session
                .recheck(&store.with_side_chat(side))
                .map_err(|_| Failure::NativeUnavailable)
        })
        .await
    {
        Ok(()) => Json(value).into_response(),
        Err(reason) => unavailable(reason),
    }
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct TasksQuery {
    session_id: String,
    id: Option<String>,
    entry: Option<String>,
}

pub(super) async fn tasks(
    State(service): State<Shared>,
    Query(query): Query<TasksQuery>,
) -> Response {
    if !valid_id(&query.session_id)
        || query.entry.is_some_and(|entry| !entry.is_empty())
        || query.id.as_ref().is_some_and(|s| {
            s.is_empty()
                || s.len() > 36
                || !s
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b':')
        })
    {
        return error(StatusCode::BAD_REQUEST, "Antigravity 任务参数无效");
    }
    let Some(entry) = service.antigravity.current() else {
        return disabled();
    };
    let result = service
        .antigravity
        .read(entry.generation, move |store| {
            store
                .tasks(&query.session_id, query.id.as_deref())
                .map_err(|_| Failure::Missing)
        })
        .await;
    match result {
        Ok(data) => Json(data).into_response(),
        Err(reason) => unavailable(reason),
    }
}

pub(super) async fn detail(
    State(service): State<Shared>,
    axum::Extension(super::TransferOwner(owner)): axum::Extension<super::TransferOwner>,
    headers: axum::http::HeaderMap,
    Query(query): Query<super::DesktopDetailQuery>,
) -> Response {
    let limit = query.history_limit.unwrap_or(40);
    if query.entry.is_some_and(|entry| !entry.is_empty())
        || !valid_id(&query.session_id)
        || !(1..=100).contains(&limit)
        || query
            .history_before
            .as_ref()
            .is_some_and(|s| s.len() > 96 || s.is_empty() || s.chars().any(char::is_control))
    {
        return error(StatusCode::BAD_REQUEST, "Antigravity 历史参数无效");
    }
    let Some(entry) = service.antigravity.current() else {
        return disabled();
    };
    let mut page = match page(
        &service,
        &owner,
        entry.generation,
        query.session_id.clone(),
        query.history_before,
        limit,
    )
    .await
    {
        Ok(page) => page,
        Err(response) => return response,
    };
    decorate(
        &service,
        &owner,
        entry.generation,
        &query.session_id,
        &mut page.session,
    )
    .await;
    let scope = super::pins::scope(super::pins::Provider::Antigravity, &entry.identity);
    if let Err(response) =
        super::pins::decorate(&service, scope, std::slice::from_mut(&mut page.session)).await
    {
        return response;
    }
    if !service.antigravity.active(entry.generation)
        || service.auth.session_owner(&headers) != Some(owner)
    {
        return disabled();
    }
    let queued = page
        .session
        .as_object_mut()
        .unwrap()
        .remove("queued")
        .unwrap_or_else(|| json!([]));
    Json(json!({"session":page.session,"readOnly":page.session["readOnly"],"connected":page.session["connected"],
        "queued":queued,
        "draftAccountIdentity":page.session["draftAccountIdentity"],"modelCatalogIdentity":page.session["modelCatalogIdentity"],
        "requests":page.session.get("requests").cloned().unwrap_or_else(||json!([])),
        "messages":page.messages,"capabilities":page.session["capabilities"],
        "history":{"before":page.before,"hasMore":page.before.is_some(),"revision":page.revision}})).into_response()
}

pub(crate) async fn workspace_root(
    service: &Gateway,
    id: &str,
    generation: Uuid,
) -> Result<PathBuf, Response> {
    if !service.local_management || !valid_id(id) {
        return Err(disabled());
    }
    let id = id.to_owned();
    service
        .antigravity
        .read(generation, move |store| {
            store.project(&id).map_err(|_| Failure::Missing)
        })
        .await
        .map_err(unavailable)
}
