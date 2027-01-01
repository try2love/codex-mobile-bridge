//! Local saved ZCode history is a separate capability from the official relay.
pub(super) use super::local_history::access;
use super::{Gateway, Shared, error};
use anyhow::{Context, Result, ensure};
use axum::{
    Json,
    extract::{Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use bridge_zcode::{
    SavedDetailOptions, SavedHistoryError, SavedHistoryStore, verify_history_paths,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use uuid::Uuid;

pub(crate) type History = super::local_history::History<SavedHistoryStore>;
impl super::local_history::LocalStore for SavedHistoryStore {
    type Error = SavedHistoryError;
    fn home(user_home: &Path) -> PathBuf {
        user_home.join(".zcode").join("v2")
    }
    fn open(home: &Path, _: &str) -> Result<Self> {
        Ok(Self::new(home.to_path_buf()))
    }
    fn configured(home: &Path) -> bool {
        home.is_dir()
    }
    fn identity(home: &Path) -> Result<String> {
        ensure!(home.is_absolute(), "ZCode 配置目录无效");
        let paths = verify_history_paths(home)?.context("未找到 ZCode 本机历史")?;
        let mut digest = Sha256::new();
        for path in [paths.index_db, paths.transcript_db] {
            let dir = bridge_platform::inspect_local_directory(
                path.parent().context("ZCode 目录不可用")?,
            )?;
            digest.update(serde_json::to_vec(&(dir.canonical_path, dir.object_id))?);
        }
        Ok(hex::encode(digest.finalize()))
    }

    fn validate(&self) -> Result<()> {
        self.list()?;
        Ok(())
    }
    fn save(profile: &mut bridge_storage::Profile, identity: Option<String>) {
        profile.zcode_history_identity = identity;
    }
    fn denied() -> Self::Error {
        SavedHistoryError::PathChanged
    }
    fn unavailable() -> Self::Error {
        SavedHistoryError::DatabaseUnavailable
    }
}
impl Gateway {
    pub(crate) async fn set_zcode_enabled(&self, enabled: bool) -> Result<()> {
        self.zcode.set_enabled(self, enabled).await
    }
}

pub(crate) fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 256 && !id.chars().any(char::is_control)
}

pub(crate) fn disabled() -> Response {
    error(StatusCode::FORBIDDEN, "ZCode 本机历史未启用或配置已变化")
}

pub(super) fn unavailable(reason: SavedHistoryError) -> Response {
    match reason {
        SavedHistoryError::PathChanged => disabled(),
        SavedHistoryError::SessionNotFound => error(StatusCode::NOT_FOUND, "找不到本机 ZCode 聊天"),
        SavedHistoryError::HistoryChanged => error(StatusCode::CONFLICT, "ZCode 历史已变化"),
        _ => error(
            StatusCode::SERVICE_UNAVAILABLE,
            "暂时无法读取 ZCode 本机历史",
        ),
    }
}

pub(super) async fn list(
    State(service): State<Shared>,
    Query(query): Query<super::DesktopListQuery>,
) -> Response {
    if query.entry.is_some_and(|entry| !entry.is_empty()) {
        return error(StatusCode::BAD_REQUEST, "ZCode 入口无效");
    }
    let Some(entry) = service.zcode.current() else {
        return disabled();
    };
    match service
        .zcode
        .read(entry.generation, |store| store.list())
        .await
    {
        Ok(listing) => {
            let mut value = json!(listing);
            let rows = value["sessions"].as_array_mut().unwrap();
            let scope = super::pins::scope(super::pins::Provider::Zcode, &entry.identity);
            if let Err(response) = super::pins::decorate(&service, scope, rows).await {
                return response;
            }
            if !service.zcode.active(entry.generation) {
                return disabled();
            }
            for item in rows {
                item["access"] = access();
            }
            Json(value).into_response()
        }
        Err(reason) => unavailable(reason),
    }
}

pub(super) async fn detail(
    State(service): State<Shared>,
    Query(query): Query<super::DesktopDetailQuery>,
) -> Response {
    if query.entry.is_some_and(|entry| !entry.is_empty())
        || !valid_id(&query.session_id)
        || query
            .history_limit
            .is_some_and(|limit| !(1..=100).contains(&limit))
        || query
            .history_before
            .as_ref()
            .is_some_and(|id| id.is_empty() || id.len() > 512 || id.chars().any(char::is_control))
    {
        return error(StatusCode::BAD_REQUEST, "ZCode 历史参数无效");
    }
    let Some(entry) = service.zcode.current() else {
        return disabled();
    };
    let options = SavedDetailOptions {
        history_before: query.history_before,
        history_limit: query.history_limit,
        history_sync: false,
    };
    match service
        .zcode
        .read(entry.generation, move |store| {
            store.detail(&query.session_id, &options)
        })
        .await
    {
        Ok(detail) => {
            let mut value = json!(detail);
            value["session"]["access"] = access();
            let scope = super::pins::scope(super::pins::Provider::Zcode, &entry.identity);
            if let Err(response) =
                super::pins::decorate(&service, scope, std::slice::from_mut(&mut value["session"]))
                    .await
            {
                return response;
            }
            if !service.zcode.active(entry.generation) {
                return disabled();
            }
            Json(value).into_response()
        }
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
        .zcode
        .read(generation, move |store| {
            let target = store.target(&id)?;
            let path = Path::new(&target.cwd);
            if target.archived
                || target.index_only
                || !path.is_absolute()
                || path.parent().is_none()
            {
                return Err(SavedHistoryError::InvalidWorkspace);
            }
            bridge_platform::inspect_local_directory(path)
                .map_err(|_| SavedHistoryError::InvalidWorkspace)?;
            path.canonicalize()
                .map_err(|_| SavedHistoryError::InvalidWorkspace)
        })
        .await
        .map_err(|_| error(StatusCode::NOT_FOUND, "ZCode 项目不可用"))
}

pub(super) fn client(service: &Gateway) -> Value {
    let enabled = service.zcode.current().is_some();
    json!({"id":"zcode","name":"ZCode","enabled":enabled,"configured":service.zcode.configured(),"selectable":true,
        "manageEnabled":service.local_management,"connected":false,"readOnly":true,"running":false,
        "historyAvailable":enabled,"connectionState":if enabled {"history-only"} else {"disabled"}})
}
