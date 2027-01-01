//! Only the process starting bridge-cli chooses the plugin. The authenticated
//! local client switch can enable that one binding or revoke it.
mod control;
mod creation;
pub(crate) use control::Controls;
pub(super) use control::projects;
pub(super) use control::{decorate, routes, scoped_upload};

use super::{
    Gateway, Shared, error,
    local_history::{self, ImageQuery, access, image_response},
};
use anyhow::{Result, ensure};
use axum::{
    Json,
    extract::{Path, Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use bridge_providers::deepseek::{
    ImageSource, Notice, NotificationScanner, Page, Pinned, SessionWatch, Verified,
};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    path::{Path as FsPath, PathBuf},
    sync::Arc,
    time::Duration,
};
use uuid::Uuid;

pub(crate) type History = local_history::History<Verified>;

// A new account may need the full seven-second catalog request in
// addition to the local identity, session and registration checks.
const PLUGIN_READ_TIMEOUT: Duration = Duration::from_secs(8);

pub(crate) enum Failure {
    Disabled,
    Unavailable,
    Changed,
}

impl local_history::LocalStore for Verified {
    type Error = Failure;
    const READ_TIMEOUT: Duration = PLUGIN_READ_TIMEOUT;
    fn home(file: &FsPath) -> PathBuf {
        file.to_owned()
    }
    fn open(file: &FsPath, expected: &str) -> Result<Self> {
        Self::load_registered(file, expected)
    }
    fn configured(file: &FsPath) -> bool {
        file.file_name().is_some_and(|name| name == "binding.json") && file.is_file()
    }
    fn identity(file: &FsPath) -> Result<String> {
        ensure!(file.is_absolute(), "请指定 Harness 绑定文件的绝对路径");
        Pinned::read(file)?.identity()
    }
    fn validate(&self) -> Result<()> {
        plugin_read(self.sessions())?;
        Ok(())
    }
    fn save(profile: &mut bridge_storage::Profile, identity: Option<String>) {
        profile.deepseek_history_identity = identity;
    }
    fn denied() -> Failure {
        Failure::Disabled
    }
    fn unavailable() -> Failure {
        Failure::Unavailable
    }
}

// LocalStore executes validation and reads on bounded blocking workers. Run
// the shared asynchronous transport there, keeping its permit until timeout.
fn plugin_read<T>(request: impl Future<Output = Result<T>>) -> Result<T> {
    tokio::runtime::Handle::current()
        .block_on(async { tokio::time::timeout(PLUGIN_READ_TIMEOUT, request).await? })
}

impl History {
    pub(crate) fn from_binding(file: &FsPath, saved: Option<String>) -> Self {
        let enabled = saved.filter(|expected| {
            file.is_absolute()
                && Pinned::read(file).and_then(|p| p.identity()).as_ref().ok() == Some(expected)
        });
        Self::new(file, enabled)
    }

    pub(super) async fn sessions(
        self: &Arc<Self>,
        generation: Uuid,
    ) -> Result<Vec<Value>, Failure> {
        self.read(generation, |plugin| {
            plugin_read(plugin.sessions()).map_err(|_| Failure::Unavailable)
        })
        .await
    }

    pub(crate) async fn watch_session(
        self: &Arc<Self>,
        generation: Uuid,
        id: String,
    ) -> Option<SessionWatch> {
        // Resolve the public ID under the normal directory and registration
        // guards. The long wait must not hold one of the four history workers.
        self.read_waiting(generation, move |plugin| {
            plugin_read(plugin.watch_session(&id)).map_err(|_| Failure::Unavailable)
        })
        .await
        .ok()
    }

    pub(crate) async fn revisions(
        self: &Arc<Self>,
        generation: Uuid,
        selected: HashSet<String>,
    ) -> Option<(u64, HashMap<String, u64>)> {
        // A burst of foreground reads must not look like a disconnected
        // plugin to all subscribed pages. Only one hub poll runs at a time.
        self.read_waiting(generation, move |plugin| {
            plugin_read(plugin.watch_revisions(generation, &selected))
                .map_err(|_| Failure::Unavailable)
        })
        .await
        .ok()
    }

    pub(crate) async fn notification_session(
        self: &Arc<Self>,
        generation: Uuid,
        id: &str,
        request: Option<Uuid>,
    ) -> bool {
        if !valid_id(id) {
            return false;
        }
        let id = id.to_owned();
        self.read_waiting(generation, move |plugin| {
            plugin_read(plugin.notification_session(&id, request)).map_err(|_| Failure::Unavailable)
        })
        .await
        .unwrap_or(false)
    }

    pub(crate) async fn poll_notifications(
        self: &Arc<Self>,
        generation: Uuid,
        scanner: &mut NotificationScanner,
    ) -> Vec<(String, Notice)> {
        let mut current = std::mem::take(scanner);
        let result = self
            .read_waiting(generation, move |plugin| {
                let notices = plugin_read(current.poll(&plugin, generation))
                    .map_err(|_| Failure::Unavailable)?;
                Ok((current, notices))
            })
            .await;
        if let Ok((next, notices)) = result {
            *scanner = next;
            return notices;
        }
        Vec::new()
    }
}

pub(crate) fn valid_id(id: &str) -> bool {
    Uuid::parse_str(id).is_ok_and(|uuid| uuid.get_version_num() == 5 && uuid.to_string() == id)
}

pub(crate) fn disabled() -> Response {
    error(StatusCode::FORBIDDEN, "Harness 本机历史未启用或档案已变化")
}

fn unavailable(reason: Failure) -> Response {
    match reason {
        Failure::Disabled => disabled(),
        Failure::Unavailable => error(
            StatusCode::SERVICE_UNAVAILABLE,
            "暂时无法读取 Harness 原生会话",
        ),
        Failure::Changed => error(StatusCode::CONFLICT, "Harness 历史已变化，请刷新聊天"),
    }
}

pub(super) fn client(service: &Gateway) -> Value {
    let enabled = service.deepseek.current().is_some();
    json!({"id":"deepseek","name":"DeepSeek Harness","enabled":enabled,"bindingMode":"manual",
        "configured":service.deepseek.configured(),"selectable":true,"canQuitDesktop":false,
        "manageEnabled":service.local_management,"connected":false,"readOnly":true,"running":false,
        "historyAvailable":enabled,"connectionState":if enabled {"history-only"} else {"disabled"},
        "setupStatus":if enabled {"history-only"} else {"disabled"},
        "capabilities":{"accounts":enabled && service.local_management,"management":false,"create":enabled && service.local_management,"send":false,"resume":false}})
}

pub(super) async fn account_panel(service: &Gateway, models: bool) -> Response {
    let Some(entry) = service.deepseek.current() else {
        return disabled();
    };
    let result = service
        .deepseek
        .read(entry.generation, move |plugin| {
            plugin_read(plugin.query(Some(models))).map_err(|_| Failure::Unavailable)
        })
        .await;
    match result {
        Ok(value) if service.deepseek.active(entry.generation) => Json(value).into_response(),
        Ok(_) => disabled(),
        Err(reason) => unavailable(reason),
    }
}

pub(super) async fn list(
    State(service): State<Shared>,
    Query(query): Query<super::DesktopListQuery>,
) -> Response {
    if query.entry.is_some_and(|entry| !entry.is_empty()) {
        return error(StatusCode::BAD_REQUEST, "Harness 入口无效");
    }
    let Some(entry) = service.deepseek.current() else {
        return disabled();
    };
    match service.deepseek.sessions(entry.generation).await {
        Ok(mut sessions) => {
            let scope = super::pins::scope(super::pins::Provider::Deepseek, &entry.identity);
            if let Err(response) = super::pins::decorate(&service, scope, &mut sessions).await {
                return response;
            }
            if !service.deepseek.active(entry.generation) {
                return disabled();
            }
            for session in &mut sessions {
                session["access"] = access();
            }
            Json(json!({"sessions":sessions,"connected":false,"readOnly":true,"capabilities":{"create":service.local_management}})).into_response()
        }
        Err(reason) => unavailable(reason),
    }
}

pub(crate) type Images = local_history::Images<ImageSource>;

pub(super) async fn page(
    service: &Gateway,
    generation: Uuid,
    id: String,
    before: Option<String>,
    limit: usize,
) -> Result<Page, Response> {
    let session = id.clone();
    let mut page = service
        .deepseek
        .read_waiting(generation, move |plugin| {
            plugin_read(plugin.page(generation, &session, before.as_deref(), limit)).map_err(|_| {
                if before.is_some() {
                    Failure::Changed
                } else {
                    Failure::Unavailable
                }
            })
        })
        .await
        .map_err(unavailable)?;
    page.session["access"] = access();
    service
        .deepseek_images
        .remember(generation, &id, std::mem::take(&mut page.images));
    Ok(page)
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
            .is_some_and(|c| c.is_empty() || c.len() > 2113 || c.chars().any(char::is_control))
    {
        return error(StatusCode::BAD_REQUEST, "Harness 历史参数无效");
    }
    let Some(entry) = service.deepseek.current() else {
        return disabled();
    };
    let checkpoint = service
        .mobile_events
        .desktop_checkpoint(crate::notifications::DEEPSEEK_HOST, &query.session_id);
    let mut page = match page(
        &service,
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
    let scope = super::pins::scope(super::pins::Provider::Deepseek, &entry.identity);
    if let Err(response) =
        super::pins::decorate(&service, scope, std::slice::from_mut(&mut page.session)).await
    {
        return response;
    }
    if !service.deepseek.active(entry.generation)
        || service.auth.session_owner(&headers) != Some(owner)
    {
        return disabled();
    }
    Json(json!({"session":page.session,"readOnly":page.session["readOnly"],"connected":page.session["connected"],
        "requests":page.session["requests"],"draftAccountIdentity":page.session["draftAccountIdentity"],
        "notificationRead":checkpoint,
        "messages":page.messages,"capabilities":page.session["capabilities"],
        "history":{"before":page.before,"hasMore":page.before.is_some(),"revision":page.revision}})).into_response()
}

pub(super) async fn image(
    State(service): State<Shared>,
    Path(id): Path<String>,
    Query(query): Query<ImageQuery>,
) -> Response {
    if !query.valid(&id) || !valid_id(&query.session_id) {
        return error(StatusCode::BAD_REQUEST, "Harness 图片参数无效");
    }
    let Some(entry) = service.deepseek.current() else {
        return disabled();
    };
    let Some(source) = service
        .deepseek_images
        .get(entry.generation, &query.session_id, &id)
    else {
        return error(StatusCode::NOT_FOUND, "请重新加载聊天中的图片");
    };
    let image = service
        .deepseek
        .read(entry.generation, move |plugin| {
            let value = plugin_read(plugin.history_image(&query.session_id, &source))
                .map_err(|_| Failure::Unavailable)?;
            let data = STANDARD
                .decode(value.data)
                .map_err(|_| Failure::Unavailable)?;
            Ok((value.media_type, data))
        })
        .await;
    match image {
        Ok((mime, data)) => image_response(&mime, data, query.download.is_some()),
        Err(reason) => unavailable(reason),
    }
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
        .deepseek
        .read_waiting(generation, move |plugin| {
            plugin_read(plugin.project(&id)).map_err(|_| Failure::Unavailable)
        })
        .await
        .map_err(unavailable)
}
