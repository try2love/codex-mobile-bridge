//! Read-only history negotiation for the existing Web and mobile workbench.
mod body;
mod files;
mod projection;
mod query;
mod reviews;
mod source;

use super::{Gateway, Options, Shared, TransferOwner, error, remote_library};
use axum::{
    Json,
    extract::{Extension, Path, RawQuery, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use projection::{Row, View};
use query::{Mode, Query};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use source::Source;
use std::{
    collections::VecDeque,
    sync::Mutex,
    time::{Duration, Instant},
};
use tokio::sync::Semaphore;
use uuid::Uuid;

const PAGES_PER_READ: usize = 3;
const MAX_WINDOW_BYTES: usize = 8 * 1024 * 1024;
const MAX_WINDOW_ROWS: usize = 4096;
const MAX_PENDING_BYTES: usize = 16 * 1024 * 1024;
const SCAN_TTL: Duration = Duration::from_secs(60);

fn digest(value: impl serde::Serialize) -> String {
    let bytes = serde_json::to_vec(&value).expect("history projection is JSON");
    hex::encode(&Sha256::digest(bytes)[..12])
}

fn changed() -> Response {
    (
        StatusCode::CONFLICT,
        Json(json!({"code":"sync_cursor_changed", "error":"历史记录已变化，请更新聊天"})),
    )
        .into_response()
}

fn reset() -> Value {
    json!({"pending":true, "scanReset":true})
}

fn invalid() -> Response {
    error(StatusCode::BAD_REQUEST, "无效的历史同步参数")
}

#[derive(Default)]
struct Scan {
    epoch: String,
    latest_meta: Value,
    before: Option<String>,
    checkpoint: Option<Value>,
    rows: Vec<Row>,
    discarded: bool,
    bytes: usize,
}

struct Pending {
    token: String,
    created: Instant,
    binding: String,
    query: Query,
    scan: Scan,
}

pub(crate) struct Scans {
    pub(super) recent_scan_bytes: usize,
    #[cfg(test)]
    pub(super) test_observer: Option<fn(&std::path::Path, Uuid) -> Option<String>>,
    permits: Semaphore,
    watches: Semaphore,
    pending: Mutex<VecDeque<Pending>>,
}

impl Default for Scans {
    fn default() -> Self {
        Self {
            recent_scan_bytes: MAX_WINDOW_BYTES / 4,
            #[cfg(test)]
            test_observer: None,
            permits: Semaphore::new(4),
            watches: Semaphore::new(16),
            pending: Mutex::default(),
        }
    }
}

impl Scans {
    fn take(&self, token: &str, binding: &str, query: &Query) -> Option<Scan> {
        let mut queue = self.pending.lock().unwrap();
        let pos = queue.iter().position(|item| {
            item.token == token && item.binding == binding && &item.query == query
        })?;
        let pending = queue.remove(pos)?;
        (pending.created.elapsed() < SCAN_TTL).then_some(pending.scan)
    }

    fn save(&self, binding: String, query: Query, scan: Scan) -> Value {
        let token = Uuid::new_v4().simple().to_string();
        let mut queue = self.pending.lock().unwrap();
        queue.retain(|item| item.created.elapsed() < SCAN_TTL);
        let mut bytes = queue.iter().map(|item| item.scan.bytes).sum::<usize>() + scan.bytes;
        while queue.len() >= 16 || bytes > MAX_PENDING_BYTES {
            let Some(item) = queue.pop_front() else { break };
            bytes -= item.scan.bytes;
        }
        queue.push_back(Pending {
            token: token.clone(),
            created: Instant::now(),
            binding,
            query,
            scan,
        });
        json!({"pending":true,"scan":token})
    }
}

pub(super) async fn codex(
    State(service): State<Shared>,
    Path(id): Path<Uuid>,
    RawQuery(raw): RawQuery,
    Extension(TransferOwner(owner)): Extension<TransferOwner>,
    headers: HeaderMap,
) -> Response {
    let Ok(query) = Query::parse(raw.as_deref().unwrap_or_default()) else {
        return invalid();
    };
    if query.session_id.is_some() || id.is_nil() {
        return invalid();
    }
    let options = Options {
        host: query.host.clone(),
        entry: query.entry.clone(),
        ..Default::default()
    };
    let remote = match remote_library(&service, &options).await {
        Ok(None) if !options.local() => return invalid(),
        Ok(remote) => remote,
        Err(response) => return response,
    };
    read(
        &service,
        Source::Codex {
            id,
            remote,
            login: owner.clone(),
        },
        query,
        owner,
        headers,
    )
    .await
}

pub(super) async fn claude(
    State(service): State<Shared>,
    RawQuery(raw): RawQuery,
    Extension(TransferOwner(owner)): Extension<TransferOwner>,
    headers: HeaderMap,
) -> Response {
    let Ok(query) = Query::parse(raw.as_deref().unwrap_or_default()) else {
        return invalid();
    };
    let Some(id) = query.session_id.clone() else {
        return invalid();
    };
    if !matches!(query.host.as_deref(), None | Some("local")) {
        return invalid();
    }
    if query
        .entry
        .as_deref()
        .is_some_and(|entry| !entry.is_empty())
    {
        return error(
            StatusCode::NOT_IMPLEMENTED,
            "当前只支持已选择的 Claude CLI 配置",
        );
    }
    let remote = if service.claude.session_uuid(&id).is_some() {
        None
    } else if let Some(target) = super::claude_ssh::Target::for_session(&service, &id).await {
        Some(target)
    } else {
        return invalid();
    };
    read(
        &service,
        Source::Claude {
            id,
            remote,
            login: owner.clone(),
        },
        query,
        owner,
        headers,
    )
    .await
}

pub(super) async fn zcode(
    State(service): State<Shared>,
    RawQuery(raw): RawQuery,
    Extension(TransferOwner(owner)): Extension<TransferOwner>,
    headers: HeaderMap,
) -> Response {
    let Ok(query) = Query::parse(raw.as_deref().unwrap_or_default()) else {
        return invalid();
    };
    let Some(id) = query.session_id.clone() else {
        return invalid();
    };
    if !super::zcode::valid_id(&id)
        || !matches!(query.host.as_deref(), None | Some("local"))
        || query.entry.as_ref().is_some_and(|entry| !entry.is_empty())
    {
        return invalid();
    }
    let Some(entry) = service.zcode.current() else {
        return super::zcode::disabled();
    };
    let generation = entry.generation;
    let source = Source::Zcode {
        id,
        generation,
        identity: entry.identity,
    };
    let response = read(&service, source, query, owner, headers).await;
    if !service.zcode.active(generation) {
        return super::zcode::disabled();
    }
    response
}

pub(super) async fn deepseek(
    State(service): State<Shared>,
    RawQuery(raw): RawQuery,
    Extension(TransferOwner(owner)): Extension<TransferOwner>,
    headers: HeaderMap,
) -> Response {
    let Ok(query) = Query::parse(raw.as_deref().unwrap_or_default()) else {
        return invalid();
    };
    let Some(id) = query.session_id.clone() else {
        return invalid();
    };
    if !super::deepseek::valid_id(&id)
        || !matches!(query.host.as_deref(), None | Some("local"))
        || query.entry.as_ref().is_some_and(|entry| !entry.is_empty())
    {
        return invalid();
    }
    let Some(entry) = service.deepseek.current() else {
        return super::deepseek::disabled();
    };
    let generation = entry.generation;
    let source = Source::Deepseek {
        id,
        generation,
        identity: entry.identity,
        login: owner.clone(),
    };
    let response = read(&service, source, query, owner, headers).await;
    if !service.deepseek.active(generation) {
        return super::deepseek::disabled();
    }
    response
}

pub(super) async fn antigravity(
    State(service): State<Shared>,
    RawQuery(raw): RawQuery,
    Extension(TransferOwner(owner)): Extension<TransferOwner>,
    headers: HeaderMap,
) -> Response {
    let Ok(query) = Query::parse(raw.as_deref().unwrap_or_default()) else {
        return invalid();
    };
    let Some(id) = query.session_id.clone() else {
        return invalid();
    };
    if !super::antigravity::valid_id(&id)
        || !matches!(query.host.as_deref(), None | Some("local"))
        || query.entry.as_ref().is_some_and(|entry| !entry.is_empty())
    {
        return invalid();
    }
    let Some(entry) = service.antigravity.current() else {
        return super::antigravity::disabled();
    };
    let generation = entry.generation;
    let source = Source::Antigravity {
        id,
        generation,
        identity: entry.identity,
        login: owner.clone(),
    };
    let response = read(&service, source, query, owner, headers).await;
    if !service.antigravity.active(generation) {
        return super::antigravity::disabled();
    }
    response
}

async fn read(
    service: &Gateway,
    source: Source,
    query: Query,
    owner: String,
    headers: HeaderMap,
) -> Response {
    let authorized = || service.auth.session_owner(&headers).as_deref() == Some(owner.as_str());
    let result = if let Mode::Watch { wait_ms } = query.mode {
        let Ok(_watch) = service.history_scans.watches.try_acquire() else {
            return error(StatusCode::TOO_MANY_REQUESTS, "历史订阅繁忙，请稍后重试");
        };
        let deadline = tokio::time::Instant::now() + Duration::from_millis(wait_ms);
        let mut invalidations = service.updates.subscribe_session_invalidations();
        let _harness = match &source {
            Source::Deepseek { id, generation, .. } if wait_ms > 0 && query.condition.is_some() => {
                service
                    .updates
                    .watch_deepseek(&service.deepseek, *generation, id)
            }
            _ => None,
        };
        loop {
            if !authorized() {
                return error(StatusCode::UNAUTHORIZED, "请登录");
            }
            let version = match source.watch(service).await {
                Ok(version) => version,
                Err(response) => return response,
            };
            let same = query.condition.as_ref() == Some(&version);
            if !same || tokio::time::Instant::now() >= deadline {
                break Ok(json!({"version":version,"notModified":same,"waitSupported":true}));
            }
            let wake = deadline.min(tokio::time::Instant::now() + Duration::from_secs(1));
            tokio::select! {
                _ = tokio::time::sleep_until(wake) => {},
                _ = async {
                    use crate::updates::Invalidation;
                    while let Ok(event) = invalidations.recv().await {
                        match (&source, event) {
                            (Source::Codex { id, remote: None, .. }, Invalidation::Session(thread)) if *id == thread => break,
                            (Source::Deepseek { id, generation, .. }, Invalidation::Deepseek { id: changed, generation: owner })
                                if *generation == owner && *id == changed => break,
                            (Source::Claude { id, remote: None, .. }, Invalidation::Claude { id: native, login })
                                if service.local_management && login == owner && service.claude.session_uuid(id) == Some(native) => break,
                            _ => continue,
                        }
                    }
                } => {},
            }
        }
    } else {
        let Ok(_permit) = service.history_scans.permits.try_acquire() else {
            return error(StatusCode::SERVICE_UNAVAILABLE, "历史读取繁忙，请稍后重试");
        };
        let binding = source.binding(&owner);
        synchronize(service, source, query, binding).await
    };
    if !authorized() {
        return error(StatusCode::UNAUTHORIZED, "请登录");
    }
    match result {
        Ok(value) => Json(value).into_response(),
        Err(response) => response,
    }
}

async fn synchronize(
    service: &Gateway,
    source: Source,
    mut query: Query,
    binding: String,
) -> Result<Value, Response> {
    let mut scan = if let Some(token) = query.scan.take() {
        let Some(scan) = service.history_scans.take(&token, &binding, &query) else {
            return Ok(reset());
        };
        scan
    } else {
        // A completion arriving during any part of a multi-page read stays unread.
        Scan {
            checkpoint: source.checkpoint(service),
            ..Default::default()
        }
    };
    for _ in 0..PAGES_PER_READ {
        let mut batch = source.load(service, scan.before.clone(), 100).await?;
        if batch.reset || (!scan.epoch.is_empty() && scan.epoch != batch.epoch) {
            return Ok(reset());
        }
        if batch.before.is_some() && batch.before == scan.before {
            return Err(changed());
        }
        if scan.epoch.is_empty() {
            scan.latest_meta = batch.meta;
        }
        // An older-page scan may discard the head before reaching its anchor.
        if scan.latest_meta.get("latestUserTurnId").is_none()
            && let Some(input) = batch
                .rows
                .iter()
                .rev()
                .find(|row| row.fork.is_some() && row.data["role"] == "user")
        {
            scan.latest_meta["latestUserTurnId"] = input.data["turnId"].clone();
        }
        scan.epoch = batch.epoch;
        scan.before = batch.before;
        batch.rows.append(&mut scan.rows);
        scan.rows = batch.rows;
        // Provider-native events can expand to multiple rows. Bound the final
        // batch too, even if this read needs no continuation token.
        scan.bytes = scan.rows.iter().map(|row| row.bytes).sum();
        if scan.rows.len() > MAX_WINDOW_ROWS || scan.bytes > MAX_WINDOW_BYTES {
            return Err(error(StatusCode::PAYLOAD_TOO_LARGE, "历史同步窗口超过限制"));
        }
        let more = scan.before.is_some();
        let mut view = View::new(&scan.rows, source.is_desktop());
        let budget = service.history_scans.recent_scan_bytes;
        if more && scan.bytes >= budget && matches!(query.mode, Mode::Recent { turns: None }) {
            view.bound_recent(budget);
        }
        if more && view.needs_older(&query) {
            // Do not accumulate unrelated newer pages while looking for a distant anchor.
            if let Some(keep) = view.retain_prefix(&query)
                && keep < scan.rows.len()
            {
                scan.rows.truncate(keep);
                scan.discarded = true;
            }
            scan.bytes = scan.rows.iter().map(|row| row.bytes).sum();
            continue;
        }
        if let Mode::Body {
            key,
            version,
            offset,
            file,
        } = &query.mode
        {
            if let Some(review) = view.reviews.get(key) {
                let index = file.ok_or_else(invalid)?;
                let version = version.as_deref().ok_or_else(invalid)?;
                if version != review.version() {
                    return Err(changed());
                }
                let mut meta = scan.latest_meta.clone();
                source.decorate(service, &scan.epoch, &mut meta).await?;
                if meta["activeTurnId"].as_str() == Some(&review.turn) {
                    return Err(changed());
                }
                if query.file_context {
                    return review.context(index, *offset);
                }
                return review
                    .body(service, &source, index, *offset, query.condition.as_deref())
                    .await;
            }
            if query.file_context {
                return Err(changed());
            }
            let Some(row) = scan.rows.iter().find(|row| row.key() == key) else {
                return Err(changed());
            };
            if query.blocks.is_some() && version.as_deref() != Some(row.version()) {
                return Err(changed());
            }
            let offset = if version.as_deref() == Some(row.version()) {
                *offset
            } else {
                0
            };
            let mut body = source
                .body(
                    service,
                    row,
                    offset,
                    *file,
                    query.condition.as_deref(),
                    query.blocks,
                )
                .await?;
            files::attach(
                service,
                &source,
                &scan.latest_meta,
                std::slice::from_ref(row),
                &mut body,
            )
            .await;
            body::pack(&mut body, &query.reuse);
            return Ok(body);
        }
        let mut meta = scan.latest_meta;
        source.decorate(service, &scan.epoch, &mut meta).await?;
        if meta["access"]["canEditMessages"] == true {
            view.enable_message_actions();
        }
        let active = meta["activeTurnId"].as_str();
        let mut page = view.page(&query, more, !more && !scan.discarded, active)?;
        files::attach(service, &source, &meta, &scan.rows, &mut page).await;
        if matches!(query.mode, Mode::Recent { .. }) {
            page["sourceVersion"] = json!(source.version(&scan.epoch, &meta));
        }
        if !matches!(query.mode, Mode::Process { .. }) {
            source.attach_meta(&mut page, meta, scan.checkpoint);
        }
        return Ok(page);
    }
    Ok(service.history_scans.save(binding, query, scan))
}

pub(super) async fn fork_point(
    service: &Gateway,
    owner: &bridge_domain::ThreadProvenance,
    key: &str,
    version: &str,
) -> Result<bridge_codex::live::fork::ForkPoint, Response> {
    let source = Source::Codex {
        id: owner.thread_id,
        remote: None,
        login: String::new(),
    };
    let mut before = None;
    let mut epoch = None;
    // Resolve the same opaque key the workbench received. Never accept a turn,
    // item, or file position chosen independently by the browser.
    for _ in 0..MAX_WINDOW_ROWS.div_ceil(100) {
        let batch = source.load(service, before, 100).await?;
        if batch.reset
            || epoch.get_or_insert(batch.epoch.clone()) != &batch.epoch
            || batch.meta["model_provider"] != owner.provider
            || batch.meta["access"]["source"] != json!(owner.source)
        {
            return Err(changed());
        }
        if let Some(row) = batch.rows.into_iter().find(|row| row.key() == key) {
            let cwd = std::path::PathBuf::from(batch.meta["cwd"].as_str().ok_or_else(changed)?);
            let canonical = tokio::task::spawn_blocking(move || cwd.canonicalize())
                .await
                .map_err(|_| changed())?
                .map_err(|_| changed())?;
            if canonical != std::path::Path::new(owner.cwd.as_str()) {
                return Err(changed());
            }
            return row
                .fork
                .filter(|_| row.data["version"] == version)
                .ok_or_else(changed);
        }
        before = batch.before;
        if before.is_none() {
            break;
        }
    }
    Err(changed())
}
