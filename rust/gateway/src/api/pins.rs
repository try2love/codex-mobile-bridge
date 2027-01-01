//! Bridge-only preferences. A pin never opens a thread or invokes a native writer.
use super::{
    Gateway, Options, RemoteLibrary, Shared, antigravity, claude_ssh, codex_enabled, deepseek,
    error, remote_library, zcode,
};
use axum::{
    Json,
    extract::{Path, Query, RawQuery, State, rejection::JsonRejection},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use bridge_app::{MAX_PIN_REVISION, SessionPins};
use bridge_domain::{Page, Search};
use bridge_storage::{Directory, Profile};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use uuid::Uuid;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Provider {
    Codex,
    Claude,
    Deepseek,
    Antigravity,
    Zcode,
}

pub(super) fn scope(provider: Provider, identity: impl Serialize) -> String {
    let data = serde_json::to_vec(&(provider, identity)).expect("session scope");
    hex::encode(Sha256::digest(data))
}

pub(crate) fn local(directory: &Directory, profile: &Profile) -> SessionPins {
    let home = profile.codex_home.as_os_str().as_encoded_bytes();
    SessionPins::new(directory.root(), scope(Provider::Codex, ("local", home)))
}

fn codex_pins(service: &Gateway, remote: Option<&RemoteLibrary>) -> SessionPins {
    match remote {
        Some(target) => service.pins.scoped(scope(
            Provider::Codex,
            (
                service.profile.codex_home.as_os_str().as_encoded_bytes(),
                &target.host_id,
                &target.read_scope,
            ),
        )),
        None => service.pins.clone(),
    }
}

pub(super) fn claude_scope(service: &Gateway) -> String {
    scope(
        Provider::Claude,
        service.claude.profile_dir().as_os_str().as_encoded_bytes(),
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Host {
    host: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct Request {
    session_id: Option<String>,
    pinned: bool,
    client_id: Option<Uuid>,
    revision: Option<u64>,
}

struct Target {
    pins: SessionPins,
    provider: Provider,
    id: String,
    host: Option<String>,
}

fn invalid() -> Response {
    error(StatusCode::BAD_REQUEST, "聊天置顶设置无效")
}

fn unavailable() -> Response {
    error(StatusCode::SERVICE_UNAVAILABLE, "无法读写聊天置顶设置")
}

pub(super) async fn codex(
    State(service): State<Shared>,
    Path(id): Path<Uuid>,
    Query(host): Query<Host>,
    headers: HeaderMap,
    body: Result<Json<Request>, JsonRejection>,
) -> Response {
    let Ok(Json(request)) = body else {
        return invalid();
    };
    if request.session_id.is_some() || id.is_nil() {
        return invalid();
    }
    let options = Options {
        host: host.host,
        ..Default::default()
    };
    let remote = match remote_library(&service, &options).await {
        Ok(remote) => remote,
        Err(response) => return response,
    };
    let pins = codex_pins(&service, remote.as_ref());
    let host = options.host.unwrap_or_else(|| "local".into());
    let guard = service.profile_write_lock.clone().lock_owned().await;
    if !codex_enabled(&service) && !remote.is_some_and(|target| target.wsl) {
        return error(StatusCode::FORBIDDEN, "Codex 未启用");
    }
    let target = Target {
        pins,
        provider: Provider::Codex,
        id: id.to_string(),
        host: Some(host),
    };
    save(service, headers, guard, target, request).await
}

pub(super) async fn desktop(
    State(service): State<Shared>,
    Path(provider): Path<Provider>,
    headers: HeaderMap,
    RawQuery(query): RawQuery,
    body: Result<Json<Request>, JsonRejection>,
) -> Response {
    let Ok(Json(mut request)) = body else {
        return invalid();
    };
    let Some(id) = request.session_id.take() else {
        return invalid();
    };
    if query.is_some() || id.len() > 512 || id.chars().any(char::is_control) {
        return invalid();
    }
    let guard = service.profile_write_lock.clone().lock_owned().await;
    let environment = match provider {
        Provider::Claude if service.claude.session_uuid(&id).is_some() => claude_scope(&service),
        Provider::Claude => {
            let Some(target) = claude_ssh::Target::for_session(&service, &id).await else {
                return invalid();
            };
            target.display_scope()
        }
        Provider::Deepseek if deepseek::valid_id(&id) => {
            let Some(entry) = service.deepseek.current() else {
                return deepseek::disabled();
            };
            scope(provider, &entry.identity)
        }
        Provider::Antigravity if antigravity::valid_id(&id) => {
            let Some(entry) = service.antigravity.current() else {
                return antigravity::disabled();
            };
            scope(provider, &entry.identity)
        }
        Provider::Zcode if zcode::valid_id(&id) => {
            let Some(entry) = service.zcode.current() else {
                return zcode::disabled();
            };
            scope(provider, &entry.identity)
        }
        _ => return invalid(),
    };
    let target = Target {
        pins: service.pins.scoped(environment),
        provider,
        id,
        host: None,
    };
    save(service, headers, guard, target, request).await
}

async fn save(
    service: Shared,
    headers: HeaderMap,
    guard: tokio::sync::OwnedMutexGuard<()>,
    target: Target,
    request: Request,
) -> Response {
    if request.client_id.is_some() != request.revision.is_some()
        || request.client_id.is_some_and(|id| id.is_nil())
        || request
            .revision
            .is_some_and(|rev| !(1..=MAX_PIN_REVISION).contains(&rev))
    {
        return invalid();
    }
    // Publish under the same lock even if the browser times out during fsync.
    tokio::task::spawn_blocking(move || {
        let _guard = guard;
        if service.auth.session_owner(&headers).is_none() {
            return error(StatusCode::UNAUTHORIZED, "请登录");
        }
        let client = request.client_id.map(|id| id.to_string());
        let Ok(saved) = target.pins.set(
            &target.id,
            request.pinned,
            client.as_deref(),
            request.revision.map(|r| r as i64),
        ) else {
            return unavailable();
        };
        service.updates.list_changed(target.provider);
        let mut result = json!({"id":saved.id,"bridgePinned":saved.bridge_pinned});
        if let Some(host) = target.host {
            result["host"] = json!(host);
        }
        if let Some(client) = saved.client_id {
            result["clientId"] = json!(client);
            result["revision"] = json!(saved.revision);
        }
        Json(result).into_response()
    })
    .await
    .unwrap_or_else(|_| unavailable())
}

pub(super) async fn decorate(
    service: &Gateway,
    environment: String,
    sessions: &mut [Value],
) -> Result<(), Response> {
    if sessions.is_empty() {
        return Ok(());
    }
    let mut rows: Vec<_> = sessions
        .iter()
        .map(|session| {
            let row = bridge_app::SessionDisplayRow {
                id: session["id"].as_str().unwrap_or_default().to_owned(),
                // Saved display aliases must never shadow a native title.
                supports_native_rename: true,
                ..Default::default()
            };
            (super::organization::group(&environment, session), row)
        })
        .collect();
    let pins = service.pins.scoped(environment);
    let metadata = service.session_display.clone();
    let Ok(Ok((ids, rows))) = tokio::task::spawn_blocking(move || {
        let ids: HashSet<_> = pins.identifiers()?.into_iter().collect();
        metadata.decorate_batch(rows.iter_mut().map(|(scope, row)| (scope.as_str(), row)))?;
        Ok::<_, anyhow::Error>((ids, rows))
    })
    .await
    else {
        return Err(unavailable());
    };
    for (session, (_, row)) in sessions.iter_mut().zip(rows) {
        session["bridgePinned"] = json!(ids.contains(&row.id));
        if row.project_scope.is_some() && session["capabilities"]["organization"] != true {
            session["projectId"] = json!(row.project_id);
            session["projectName"] = json!(row.project_name);
            session["projectScope"] = json!(row.project_scope);
        }
        if row.section_scope.is_some() {
            session["sectionId"] = json!(row.section_id);
            session["sectionName"] = json!(row.section_name);
            session["sectionScope"] = json!(row.section_scope);
        }
    }
    Ok(())
}

pub(super) async fn codex_ids(
    service: &Gateway,
    remote: Option<&RemoteLibrary>,
) -> Result<HashSet<Uuid>, Response> {
    let store = codex_pins(service, remote);
    let Ok(Ok(ids)) = tokio::task::spawn_blocking(move || store.identifiers()).await else {
        return Err(unavailable());
    };
    ids.into_iter()
        .map(|id| Uuid::parse_str(&id).map_err(|_| unavailable()))
        .collect()
}

// The original web list replaces each host's prefix on Load more. The helper
// returns ordinary pages. Keep pin ids local and stop after obtaining the
// requested prefix and all matching pins, under the existing SSH deadline.
pub(super) async fn remote_page(
    remote: &RemoteLibrary,
    mut search: Search,
    prefix: bool,
    pinned: &HashSet<Uuid>,
) -> anyhow::Result<Page> {
    if pinned.is_empty() && (!prefix || search.offset == 0) {
        return remote.library.list(search).await;
    }
    let end = search.offset as usize + 100;
    let start = if prefix { 0 } else { search.offset as usize };
    search.offset = 0;
    let mut matches = Vec::new();
    let mut regular = Vec::new();
    let mut previous = None;
    loop {
        let mut page = remote.library.list(search.clone()).await?;
        anyhow::ensure!(
            !page.has_more || !page.sessions.is_empty(),
            "empty remote page"
        );
        search.offset = search
            .offset
            .checked_add(u32::try_from(page.sessions.len())?)
            .ok_or_else(|| anyhow::anyhow!("invalid page offset"))?;
        for row in page.sessions.drain(..) {
            let key = (row.updated_at, row.id);
            anyhow::ensure!(
                previous.is_none_or(|last| last > key),
                "remote index changed"
            );
            previous = Some(key);
            if pinned.contains(&row.id) {
                matches.push(row);
            } else if regular.len() < end {
                regular.push(row);
            }
        }
        let fetched = search.offset as usize;
        if !page.has_more
            || matches.len() >= end
            || (matches.len() == pinned.len() && fetched >= end)
        {
            page.has_more |= fetched > end;
            page.sessions = matches
                .into_iter()
                .chain(regular)
                .skip(start)
                .take(end - start)
                .collect();
            return Ok(page);
        }
    }
}
