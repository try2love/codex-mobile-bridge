use crate::{
    api::{Shared, error},
    server::Gateway,
};
use axum::{
    Json, Router,
    body::Body,
    extract::{Path, Query, RawQuery, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::get,
};
use bridge_domain::Source;
use bridge_providers::{git, workspace};
use bridge_storage::{Directory, FileTransferSettings};
use futures_util::StreamExt;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    io::{Seek, SeekFrom},
    path::PathBuf,
    time::Duration,
};
use tokio::{io::AsyncReadExt, sync::OwnedSemaphorePermit};
use tokio_util::io::ReaderStream;
use uuid::Uuid;

#[derive(Clone, Copy)]
enum DesktopProvider {
    Claude,
    Deepseek,
    Zcode,
    Antigravity,
}

pub(crate) fn routes() -> Router<Shared> {
    let mut router = Router::new()
        .route(
            "/api/file-transfer",
            get(read_transfer_settings).post(save_transfer_settings),
        )
        .route("/api/sessions/{id}/workspace", get(list))
        .route("/api/sessions/{id}/workspace/info", get(info))
        .route("/api/sessions/{id}/workspace/preview", get(preview))
        .route("/api/sessions/{id}/workspace/download", get(download));
    for (name, provider) in [
        ("claude", DesktopProvider::Claude),
        ("deepseek", DesktopProvider::Deepseek),
        ("zcode", DesktopProvider::Zcode),
        ("antigravity", DesktopProvider::Antigravity),
    ] {
        let path = format!("/api/desktop-sessions/{name}/workspace");
        let routes = Router::new()
            .route(&path, get(list))
            .route(&format!("{path}/info"), get(info))
            .route(&format!("{path}/preview"), get(preview))
            .route(&format!("{path}/download"), get(download))
            .layer(axum::Extension(provider));
        router = router.merge(routes);
    }
    // The workbench uses /workspace/git-*. Older Rust callers use /git-*.
    for action in [
        "git-status",
        "git-diff",
        "git-history",
        "git-commit",
        "git-history-diff",
        "git-branches",
    ] {
        let handler = get(
            move |State(service): State<Shared>,
                  Path(id): Path<Uuid>,
                  Query(query): Query<GitQuery>| {
                git_read(service, id, action, query)
            },
        );
        router = router
            .route(
                &format!("/api/sessions/{{id}}/workspace/{action}"),
                handler.clone(),
            )
            .route(&format!("/api/sessions/{{id}}/{action}"), handler);
    }
    router
}

fn transfer_settings(directory: &Directory) -> Result<FileTransferSettings, String> {
    directory
        .file_transfer_settings()
        .map_err(|_| "文件传输设置暂不可用".to_owned())
}

async fn read_transfer_settings(
    State(service): State<Shared>,
    RawQuery(query): RawQuery,
) -> Response {
    if query.is_some() {
        return error(StatusCode::BAD_REQUEST, "文件传输设置不接受查询参数");
    }
    match tokio::task::spawn_blocking(move || transfer_settings(&service.directory)).await {
        Ok(Ok(settings)) => Json(settings).into_response(),
        _ => error(StatusCode::SERVICE_UNAVAILABLE, "文件传输设置暂不可用"),
    }
}

async fn save_transfer_settings(
    State(service): State<Shared>,
    RawQuery(query): RawQuery,
    Json(value): Json<Value>,
) -> Response {
    if query.is_some() {
        return error(StatusCode::BAD_REQUEST, "文件传输设置不接受查询参数");
    }
    let settings = match FileTransferSettings::parse(&value) {
        Ok(settings) => settings,
        Err(reason) => return error(StatusCode::BAD_REQUEST, &reason.to_string()),
    };
    let write = service.profile_write_lock.clone().lock_owned().await;
    match tokio::task::spawn_blocking(move || {
        let _write = write;
        service.directory.save_file_transfer_settings(settings)
    })
    .await
    {
        Ok(Ok(())) => Json(settings).into_response(),
        _ => error(StatusCode::SERVICE_UNAVAILABLE, "文件传输设置暂不可用"),
    }
}

pub(crate) fn local_access(service: &Gateway) -> bool {
    service.local_management
        && service
            .codex_enabled
            .load(std::sync::atomic::Ordering::Acquire)
}

pub(crate) fn available(service: &Gateway, source: Source) -> bool {
    local_access(service) && matches!(source, Source::Cli | Source::Ide)
}

pub(crate) async fn local_workspace_root(
    service: &Gateway,
    thread_id: Uuid,
    host: Option<&str>,
    scope: Option<&str>,
) -> Result<PathBuf, Response> {
    if !local_access(service) {
        return Err(error(
            StatusCode::FORBIDDEN,
            "本机工作区仅可通过本机入口读取",
        ));
    }
    if !matches!(host, None | Some("local")) || !matches!(scope, None | Some("project")) {
        return Err(error(StatusCode::BAD_REQUEST, "仅支持本机当前项目工作区"));
    }
    let provenance =
        match tokio::time::timeout(Duration::from_secs(5), service.codex.provenance(thread_id))
            .await
        {
            Ok(Ok(provenance)) => provenance,
            _ => return Err(error(StatusCode::NOT_FOUND, "Codex 工作区不可用")),
        };
    if !available(service, provenance.source) {
        return Err(error(
            StatusCode::NOT_IMPLEMENTED,
            "当前仅支持本机 Codex CLI/IDE 项目工作区",
        ));
    }
    Ok(PathBuf::from(provenance.cwd.as_str()))
}

pub(crate) async fn claude_workspace_root(
    service: &Gateway,
    id: &str,
) -> Result<PathBuf, Response> {
    if !service.local_management || service.claude.session_uuid(id).is_none() {
        return Err(error(StatusCode::FORBIDDEN, "Claude 项目仅限当前本机配置"));
    }
    let store = service.claude.clone();
    let id = id.to_owned();
    match tokio::time::timeout(
        Duration::from_secs(5),
        tokio::task::spawn_blocking(move || store.history_project(&id)),
    )
    .await
    {
        Ok(Ok(Ok(root))) => Ok(root),
        _ => Err(error(StatusCode::NOT_FOUND, "Claude 项目不可用")),
    }
}

async fn read_root(
    service: &Gateway,
    thread: Option<Path<Uuid>>,
    provider: Option<axum::Extension<DesktopProvider>>,
    session: Option<&str>,
    host: Option<&str>,
    scope: Option<&str>,
) -> Result<PathBuf, Response> {
    match (thread, provider, session) {
        (Some(Path(id)), None, None) => local_workspace_root(service, id, host, scope).await,
        (None, Some(axum::Extension(provider)), Some(id))
            if matches!(host, None | Some("local")) && scope == Some("project") =>
        {
            match provider {
                DesktopProvider::Claude => claude_workspace_root(service, id).await,
                DesktopProvider::Deepseek => {
                    let entry = service
                        .deepseek
                        .current()
                        .ok_or_else(crate::api::deepseek::disabled)?;
                    crate::api::deepseek::workspace_root(service, id, entry.generation).await
                }
                DesktopProvider::Antigravity => {
                    let entry = service
                        .antigravity
                        .current()
                        .ok_or_else(crate::api::antigravity::disabled)?;
                    crate::api::antigravity::workspace_root(service, id, entry.generation).await
                }
                DesktopProvider::Zcode => {
                    let entry = service
                        .zcode
                        .current()
                        .ok_or_else(crate::api::zcode::disabled)?;
                    crate::api::zcode::workspace_root(service, id, entry.generation).await
                }
            }
        }
        _ => Err(error(StatusCode::BAD_REQUEST, "工作区来源或范围无效")),
    }
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
struct WorkspaceQuery {
    session_id: Option<String>,
    host: Option<String>,
    path: String,
    scope: Option<String>,
    hidden: bool,
    search: String,
    offset: usize,
    sort: Option<String>,
    // The original workbench sends an opaque list-cache hint. Full listings
    // remain valid when this gateway does not advertise a cached view version.
    #[serde(rename = "view")]
    _view: Option<String>,
}

async fn json_read(read: impl FnOnce() -> Result<Value, String> + Send + 'static) -> Response {
    match tokio::task::spawn_blocking(move || read().map(|value| Json(value).into_response())).await
    {
        Ok(Ok(response)) => response,
        Ok(Err(message)) => error(StatusCode::BAD_REQUEST, &message),
        Err(_) => error(StatusCode::SERVICE_UNAVAILABLE, "读取工作区失败"),
    }
}

async fn list(
    State(service): State<Shared>,
    id: Option<Path<Uuid>>,
    provider: Option<axum::Extension<DesktopProvider>>,
    Query(query): Query<WorkspaceQuery>,
) -> Result<Response, Response> {
    let root = read_root(
        &service,
        id,
        provider,
        query.session_id.as_deref(),
        query.host.as_deref(),
        query.scope.as_deref(),
    )
    .await?;
    Ok(json_read(move || {
        let mut listing = workspace::list(
            &root,
            &query.path,
            query.hidden,
            &query.search,
            query.offset,
            query.sort.as_deref().unwrap_or("name-asc"),
        )?;
        listing["canUpload"] = json!(false);
        if let Some(entries) = listing["entries"].as_array_mut() {
            for entry in entries {
                entry["downloadable"] = json!(downloadable(entry));
            }
        }
        Ok(listing)
    })
    .await)
}

fn downloadable(value: &Value) -> bool {
    value["kind"] == "file"
        && value["size"]
            .as_u64()
            .is_some_and(|size| size <= workspace::MAX_DOWNLOAD)
}

async fn info(
    State(service): State<Shared>,
    id: Option<Path<Uuid>>,
    provider: Option<axum::Extension<DesktopProvider>>,
    Query(query): Query<WorkspaceQuery>,
) -> Result<Response, Response> {
    let root = read_root(
        &service,
        id,
        provider,
        query.session_id.as_deref(),
        query.host.as_deref(),
        query.scope.as_deref(),
    )
    .await?;
    Ok(json_read(move || workspace::info(&root, &query.path)).await)
}

async fn preview(
    State(service): State<Shared>,
    id: Option<Path<Uuid>>,
    provider: Option<axum::Extension<DesktopProvider>>,
    Query(query): Query<WorkspaceQuery>,
) -> Result<Response, Response> {
    let root = read_root(
        &service,
        id,
        provider,
        query.session_id.as_deref(),
        query.host.as_deref(),
        query.scope.as_deref(),
    )
    .await?;
    Ok(json_read(move || {
        let mut value = workspace::web_preview(&root, &query.path)?;
        let policy = transfer_settings(&service.directory)?;
        if value["size"]
            .as_u64()
            .is_some_and(|size| size > policy.click_limit_bytes())
        {
            value["downloadable"] = json!(false);
        }
        value["clickDownloadMiB"] = json!(policy.click_download_mib());
        Ok(value)
    })
    .await)
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
struct GitQuery {
    host: Option<String>,
    scope: Option<String>,
    entry: Option<String>,
    path: String,
    section: Option<String>,
    offset: usize,
    limit: Option<usize>,
    collapse_untracked: bool,
    untracked_path: String,
    version: Option<String>,
    #[serde(rename = "ref")]
    reference: Option<String>,
    revision: String,
    #[serde(rename = "view")]
    _view: Option<String>,
    #[serde(rename = "includeBranches")]
    _include_branches: Option<bool>,
    #[serde(rename = "versioned")]
    _versioned: Option<bool>,
    #[serde(rename = "firstDiff")]
    _first_diff: Option<bool>,
}

async fn git_read(
    service: Shared,
    id: Uuid,
    action: &'static str,
    query: GitQuery,
) -> Result<Response, Response> {
    if !matches!(query.entry.as_deref(), None | Some("desktop")) {
        return Err(error(StatusCode::BAD_REQUEST, "未知主机"));
    }
    let root =
        local_workspace_root(&service, id, query.host.as_deref(), query.scope.as_deref()).await?;
    Ok(json_read(move || match action {
        "git-status" => {
            let state = git::status(
                &root,
                git::StatusOptions {
                    section: query.section.unwrap_or_else(|| "all".into()),
                    offset: query.offset,
                    limit: query.limit,
                    collapse_untracked: query.collapse_untracked,
                    untracked_path: query.untracked_path,
                },
            )?;
            if query
                .version
                .is_some_and(|version| state["version"] != version)
            {
                return Err("仓库已发生变化，请刷新并核对后继续查看".into());
            }
            Ok(state)
        }
        "git-diff" => git::diff(
            &root,
            &query.path,
            query.section.as_deref().unwrap_or("unstaged"),
        ),
        "git-history" => git::history(
            &root,
            query.limit.unwrap_or(40),
            query.reference.as_deref().unwrap_or("all"),
        ),
        "git-commit" => git::commit_detail(&root, &query.revision),
        "git-history-diff" => git::historical_diff(&root, &query.revision, &query.path),
        "git-branches" => git::branches(&root),
        _ => unreachable!("only registered Git reads are dispatched"),
    })
    .await)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DownloadQuery {
    #[serde(rename = "sessionId")]
    session_id: Option<String>,
    host: Option<String>,
    scope: Option<String>,
    path: String,
    info: Option<String>,
    explicit: Option<String>,
    preview: Option<String>,
}

async fn download(
    State(service): State<Shared>,
    id: Option<Path<Uuid>>,
    provider: Option<axum::Extension<DesktopProvider>>,
    Query(query): Query<DownloadQuery>,
    headers: HeaderMap,
) -> Result<Response, Response> {
    if [&query.info, &query.explicit, &query.preview]
        .into_iter()
        .flatten()
        .any(|value| value != "1")
        || query.preview.is_some() && (query.explicit.is_some() || query.info.is_some())
    {
        return Err(error(StatusCode::BAD_REQUEST, "无效下载参数"));
    }
    let root = read_root(
        &service,
        id,
        provider,
        query.session_id.as_deref(),
        query.host.as_deref(),
        query.scope.as_deref(),
    )
    .await?;
    if query.info.is_some() {
        return Ok(json_read(move || {
            let mut value = workspace::info(&root, &query.path)?;
            value["clickDownloadMiB"] =
                json!(transfer_settings(&service.directory)?.click_download_mib());
            value["locatable"] = json!(true);
            value["downloadable"] = json!(downloadable(&value));
            Ok(value)
        })
        .await);
    }
    let permit = service
        .download_slots
        .clone()
        .try_acquire_owned()
        .map_err(|_| error(StatusCode::TOO_MANY_REQUESTS, "下载任务繁忙，请稍后重试"))?;
    tokio::task::spawn_blocking(move || {
        let policy = transfer_settings(&service.directory)?;
        let snapshot = if query.explicit.is_some() {
            workspace::download_snapshot(&root, &query.path)?
        } else {
            workspace::download_snapshot_with_limit(&root, &query.path, policy.click_limit_bytes())?
        };
        let name = query.path.rsplit('/').next().unwrap_or_default();
        download_response(snapshot, name, &headers, permit)
    })
    .await
    .map_err(|_| error(StatusCode::SERVICE_UNAVAILABLE, "下载任务失败"))?
    .map_err(|message| error(StatusCode::BAD_REQUEST, &message))
}

#[derive(Debug, PartialEq, Eq)]
enum Selection {
    Full,
    Partial { start: u64, end: u64 },
    Unsatisfiable,
}

fn select_bytes(headers: &HeaderMap, size: u64, etag: &str) -> Selection {
    let mut validators = headers.get_all(header::IF_RANGE).iter();
    if validators
        .next()
        .is_some_and(|value| value.as_bytes() != etag.as_bytes())
        || validators.next().is_some()
    {
        return Selection::Full;
    }
    let mut ranges = headers.get_all(header::RANGE).iter();
    let Some((first, last)) = ranges
        .next()
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("bytes="))
        .and_then(|range| range.split_once('-'))
    else {
        return Selection::Full;
    };
    // Ignore malformed or multi-range requests. Only a valid single range can be unsatisfiable.
    if ranges.next().is_some()
        || (first.is_empty() && last.is_empty())
        || !first
            .bytes()
            .chain(last.bytes())
            .all(|digit| digit.is_ascii_digit())
    {
        return Selection::Full;
    }
    if size == 0 || first.len() > 20 || last.len() > 20 {
        return Selection::Unsatisfiable;
    }
    // A 20-digit decimal can exceed u64, which is beyond the end of any snapshot.
    let number = |digits: &str| digits.parse::<u64>().unwrap_or(u64::MAX);
    let (start, end) = if first.is_empty() {
        (size.saturating_sub(number(last)), size - 1)
    } else {
        (number(first), number(last).min(size - 1))
    };
    if start > end {
        Selection::Unsatisfiable
    } else {
        Selection::Partial { start, end }
    }
}

fn download_response(
    mut snapshot: workspace::DownloadSnapshot,
    name: &str,
    headers: &HeaderMap,
    permit: OwnedSemaphorePermit,
) -> Result<Response, String> {
    let size = snapshot.size;
    let etag = format!("\"sha256-{}\"", snapshot.sha256);
    let filename = percent_encoding::utf8_percent_encode(name, percent_encoding::NON_ALPHANUMERIC);
    let mut builder = Response::builder()
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CONTENT_TYPE, "application/octet-stream")
        .header(
            header::CONTENT_DISPOSITION,
            format!("attachment; filename*=UTF-8''{filename}"),
        )
        .header(header::ETAG, &etag);
    let length = match select_bytes(headers, size, &etag) {
        Selection::Full => size,
        Selection::Partial { start, end } => {
            snapshot
                .file
                .seek(SeekFrom::Start(start))
                .map_err(|_| "无法读取下载快照".to_owned())?;
            builder = builder
                .status(StatusCode::PARTIAL_CONTENT)
                .header(header::CONTENT_RANGE, format!("bytes {start}-{end}/{size}"));
            end - start + 1
        }
        Selection::Unsatisfiable => {
            builder = builder
                .status(StatusCode::RANGE_NOT_SATISFIABLE)
                .header(header::CONTENT_RANGE, format!("bytes */{size}"));
            0
        }
    };
    let file = tokio::fs::File::from_std(snapshot.file).take(length);
    let stream = ReaderStream::with_capacity(file, 64 * 1024).map(move |chunk| {
        // Keep the snapshot slot until the response finishes or the client disconnects.
        let _slot = &permit;
        chunk
    });
    builder
        .header(header::CONTENT_LENGTH, length)
        .body(Body::from_stream(stream))
        .map_err(|_| "无法生成下载响应".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use Selection::*;

    #[test]
    fn range_selection_follows_the_workbench_single_range_contract() {
        for (range, expected) in [
            ("bytes=1-2", Partial { start: 1, end: 2 }),
            ("bytes=2-", Partial { start: 2, end: 3 }),
            ("bytes=-1", Partial { start: 3, end: 3 }),
            ("bytes=-23", Partial { start: 0, end: 3 }),
            ("bytes=0-99999999999999999999", Partial { start: 0, end: 3 }),
            ("bytes=0-999999999999999999999", Unsatisfiable),
            ("bytes=4-", Unsatisfiable),
            ("bytes=-0", Unsatisfiable),
            ("bytes=2-1", Unsatisfiable),
            ("bytes=0-1,2-3", Full),
            ("bytes=-", Full),
            ("bytes=1-a", Full),
            ("items=0-2", Full),
        ] {
            let mut headers = HeaderMap::new();
            headers.insert(header::RANGE, range.parse().unwrap());
            assert_eq!(select_bytes(&headers, 4, "tag"), expected, "{range}");
        }
        let mut headers = HeaderMap::new();
        headers.insert(header::RANGE, "bytes=0-0".parse().unwrap());
        assert_eq!(select_bytes(&headers, 0, "tag"), Unsatisfiable);
        headers.append(header::RANGE, "bytes=1-1".parse().unwrap());
        assert_eq!(select_bytes(&headers, 4, "tag"), Full);
        headers.insert(header::RANGE, "bytes=1-".parse().unwrap());
        headers.append(header::IF_RANGE, "tag".parse().unwrap());
        headers.append(header::IF_RANGE, "tag".parse().unwrap());
        assert_eq!(select_bytes(&headers, 4, "tag"), Full);
    }
}
