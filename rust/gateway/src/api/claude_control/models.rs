use super::{CreationSelection, Gateway, Owner, Receipt, Shared, allowed, digest, error, view};
use axum::{
    Json,
    extract::{Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use bridge_app::normalization::validate_claude_creation_model;
use bridge_providers::{ClaudeAppliedSettings, ClaudeRuntimeStatus, ClaudeSessionModels};
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

#[derive(Clone)]
pub(super) struct Selection {
    pub operation: Uuid,
    pub applied: Option<ClaudeAppliedSettings>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct CatalogQuery {
    session_id: String,
    section: String,
    #[serde(rename = "refresh")]
    _refresh: Option<bool>,
}

fn identity(revision: &str, source: &ClaudeSessionModels) -> String {
    hex::encode(digest(("claude-session-models", revision, source)))
}

pub(super) async fn catalog(
    State(service): State<Shared>,
    headers: HeaderMap,
    Query(query): Query<CatalogQuery>,
) -> Response {
    let Some(login) = service.auth.session_owner(&headers) else {
        return error(StatusCode::UNAUTHORIZED, "请登录");
    };
    if !allowed(&service, &login) {
        return error(StatusCode::FORBIDDEN, "此入口仅支持读取 Claude 保存历史");
    }
    let id = &query.session_id;
    let Some(native) = service.claude.session_uuid(id) else {
        return error(StatusCode::FORBIDDEN, "仅支持当前本机 Claude CLI 会话");
    };
    if !matches!(query.section.as_str(), "models" | "skills") {
        return error(StatusCode::BAD_REQUEST, "Claude 目录请求无效");
    }
    let changed = || error(StatusCode::CONFLICT, "请核对 Claude 会话和目录后重试");
    let _dispatch = service.claude_controls.dispatch.lock().await;
    let Some(current) = view(&service, &login, id, native).await else {
        return changed();
    };
    let Some(owner) = current
        .owner
        .filter(|_| current.status == Some(ClaudeRuntimeStatus::Idle))
    else {
        return changed();
    };
    if query.section == "skills" {
        let Ok(skills) = owner.runtime.session_skills(&current.snapshot).await else {
            return changed();
        };
        if view(&service, &login, id, native)
            .await
            .is_none_or(|now| now.revision != current.revision)
        {
            return changed();
        }
        return Json(json!({"skills":skills,"capabilities":{"skills":true,"multiSkills":false}}))
            .into_response();
    }
    let Ok(source) = owner.runtime.session_models(Uuid::new_v4()).await else {
        return changed();
    };
    if view(&service, &login, id, native)
        .await
        .is_none_or(|now| now.revision != current.revision)
    {
        return changed();
    }
    // A fresh native read resolves the display after a partial write. Its old
    // operation receipt stays unknown so it can never trigger another write.
    if owner
        .settings
        .is_some_and(|change| change.applied.is_none())
    {
        let mut sessions = service.claude_controls.sessions.write().await;
        let Some(change) = sessions
            .get_mut(&native)
            .and_then(|entry| entry.settings.as_mut())
        else {
            return changed();
        };
        change.applied = Some(source.applied.clone());
        service.updates.invalidate_claude(native, &login);
    }
    let mut result = json!(source.catalog);
    result["currentModel"] = json!(source.applied.model);
    result["currentEffort"] = json!(source.applied.effort);
    result["cache"] = json!({"identity":identity(&current.revision, &source),"state":"live"});
    Json(result).into_response()
}

pub(super) async fn change(
    service: &Gateway,
    owner: &Owner,
    revision: &str,
    operation: Uuid,
    choice: CreationSelection,
) -> Receipt {
    let runtime = &owner.runtime;
    let native = runtime.session_id();
    let Ok(source) = runtime.session_models(Uuid::new_v4()).await else {
        return Receipt::Rejected;
    };
    let expected = identity(revision, &source);
    if validate_claude_creation_model(&choice, expected, Some(source.catalog.clone())).is_err()
        || !allowed(service, &owner.login)
    {
        return Receipt::Rejected;
    }
    let sessions = &service.claude_controls.sessions;
    {
        let mut sessions = sessions.write().await;
        let Some(entry) = sessions.get_mut(&native) else {
            return Receipt::Rejected;
        };
        entry.settings = Some(Selection {
            operation,
            applied: None,
        });
    }
    let applied = runtime.change_model(operation, &source, &choice).await.ok();
    let confirmed = applied.is_some();
    if let Some(entry) = sessions.write().await.get_mut(&native) {
        entry.settings = Some(Selection { operation, applied });
    }
    service.updates.invalidate_claude(native, &owner.login);
    if confirmed {
        Receipt::Accepted
    } else {
        Receipt::Unknown
    }
}
