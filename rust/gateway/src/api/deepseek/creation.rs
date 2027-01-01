//! The local management login selects an existing Harness workspace. Creating
//! a blank chat grants no authority to send, resume or change permissions.
use super::{Failure, Gateway, Shared, disabled, error, plugin_read};
use axum::{
    Json, Router,
    extract::{Query, RawQuery, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use bridge_app::DispatchFailure;
use bridge_providers::deepseek::{Creation, Selection};
use bridge_storage::CreationReservation;
use serde::Deserialize;
use serde_json::json;
use sha2::{Digest, Sha256};
use tokio::task::spawn_blocking;
use uuid::Uuid;

pub(super) fn routes() -> Router<Shared> {
    Router::new()
        .route("/api/desktop-sessions/deepseek/projects", get(projects))
        .route("/api/desktop-sessions/deepseek/create-models", get(models))
        .route("/api/desktop-sessions/deepseek/create", post(create))
}

struct Access {
    login: String,
    generation: Uuid,
    scope: [u8; 32],
}

impl Access {
    fn current(service: &Gateway, headers: &HeaderMap) -> Option<Self> {
        let generation = service.deepseek.current()?.generation;
        let login = service
            .auth
            .session_owner(headers)
            .filter(|_| service.local_management)?;
        let scope =
            Sha256::digest(serde_json::to_vec(&(service.instance, generation, &login)).ok()?)
                .into();
        Some(Self {
            login,
            generation,
            scope,
        })
    }

    fn active(&self, service: &Gateway) -> bool {
        service.auth.active_owner(&self.login) && service.deepseek.active(self.generation)
    }

    async fn resolve(&self, service: &Gateway, key: String) -> Option<Creation> {
        let scope = self.scope;
        service
            .deepseek
            .read_waiting(self.generation, move |plugin| {
                plugin_read(plugin.creation(scope, &key)).map_err(|_| Failure::Unavailable)
            })
            .await
            .ok()
            .filter(|_| self.active(service))
    }
}

fn changed() -> Response {
    error(
        StatusCode::CONFLICT,
        "Harness 项目、接入或模型已变化，请重新选择",
    )
}

async fn projects(
    State(service): State<Shared>,
    headers: HeaderMap,
    RawQuery(query): RawQuery,
) -> Response {
    let Some(access) = Access::current(&service, &headers) else {
        return disabled();
    };
    if query.is_some() {
        return error(StatusCode::BAD_REQUEST, "Harness 项目请求无效");
    }
    let scope = access.scope;
    let Ok(rows) = service
        .deepseek
        .read_waiting(access.generation, move |plugin| {
            plugin_read(plugin.creation_projects(scope)).map_err(|_| Failure::Unavailable)
        })
        .await
    else {
        return changed();
    };
    if !access.active(&service) {
        return disabled();
    }
    Json(
        json!({"projects":rows,"environments":[{"key":"desktop","name":"DeepSeek Harness",
        "surface":"desktop","host":"local","createRequiresMessage":false}],
        "browseDirectories":false,"createModels":true}),
    )
    .into_response()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ModelsQuery {
    environment: String,
    project_key: String,
    #[serde(rename = "refresh")]
    _refresh: Option<bool>,
}

async fn models(
    State(service): State<Shared>,
    headers: HeaderMap,
    Query(input): Query<ModelsQuery>,
) -> Response {
    let Some(access) = Access::current(&service, &headers) else {
        return disabled();
    };
    if input.environment != "desktop" {
        return error(StatusCode::BAD_REQUEST, "Harness 创建环境无效");
    }
    match access.resolve(&service, input.project_key).await {
        Some(target) => Json(target.catalog()).into_response(),
        None => changed(),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Request {
    id: Uuid,
    #[serde(rename = "sessionId")]
    _session_id: (),
    environment: String,
    project_key: String,
    title: Option<String>,
    #[serde(flatten)]
    selection: Selection,
}

async fn create(
    State(service): State<Shared>,
    headers: HeaderMap,
    RawQuery(query): RawQuery,
    Json(request): Json<Request>,
) -> Response {
    let Some(access) = Access::current(&service, &headers) else {
        return disabled();
    };
    if query.is_some() || request.id.is_nil() || request.environment != "desktop" {
        return error(StatusCode::BAD_REQUEST, "Harness 新建参数无效");
    }
    let Ok(slot) = service.creation_slots.clone().try_acquire_owned() else {
        return error(StatusCode::TOO_MANY_REQUESTS, "请稍后核对新建结果");
    };
    // Keep the receipt and the registration lock alive on browser disconnect.
    tokio::spawn(async move {
        let _slot = slot;
        let Ok(_dispatch) = service.deepseek_controls.dispatch.try_lock() else {
            return changed();
        };
        let result = create_once(&service, &access, request).await;
        if access.active(&service) {
            result
        } else {
            disabled()
        }
    })
    .await
    .unwrap_or_else(|_| changed())
}

async fn create_once(service: &Gateway, access: &Access, request: Request) -> Response {
    let id = request.id;
    let Some(target) = access.resolve(service, request.project_key).await else {
        return changed();
    };
    let Ok(binding) = target.binding() else {
        return changed();
    };
    let selection = request.selection;
    let intent = Sha256::digest(
        serde_json::to_vec(&(
            "harness-create",
            &access.login,
            &request.title,
            &selection.model,
            &selection.effort,
            selection.manual_model,
            selection.manual_effort,
        ))
        .unwrap(),
    )
    .into();
    let receipts = service.receipts.clone();
    match spawn_blocking(move || receipts.reserve_creation(id, intent, binding)).await {
        Ok(Ok(CreationReservation::Reserved)) => {}
        Ok(Ok(CreationReservation::Unknown)) => return unknown(id, true),
        Ok(Ok(CreationReservation::Created { thread_id, .. })) => {
            return accepted(id, thread_id, true);
        }
        _ => return changed(),
    }
    let prepared = match target.prepare(selection, request.title).await {
        Ok(prepared) => prepared,
        Err(reason) => {
            let receipts = service.receipts.clone();
            let released = spawn_blocking(move || {
                receipts.release_pending(id, intent, binding, &DispatchFailure::NotSent(reason))
            })
            .await;
            if !matches!(released, Ok(Ok(()))) {
                return unknown(id, false);
            }
            return Json(json!({"status":"blocked","id":id,"message":"请重新核对 Harness 项目、模型、思考强度和标题"})).into_response();
        }
    };
    let Ok(session) = prepared.dispatch(|| access.active(service)).await else {
        return unknown(id, false);
    };
    record_created(service, id, intent, binding, session).await
}

pub(super) fn accepted(id: Uuid, session: Uuid, replayed: bool) -> Response {
    Json(json!({"status":"ready","id":id,"replayed":replayed,"result":{"id":session}}))
        .into_response()
}

pub(super) fn unknown(id: Uuid, replayed: bool) -> Response {
    Json(json!({"status":"unknown","id":id,"replayed":replayed,"message":"请检查 Harness 原生会话，新建结果待核对"})).into_response()
}

pub(super) async fn record_created(
    service: &Gateway,
    id: Uuid,
    intent: [u8; 32],
    binding: [u8; 32],
    session: Uuid,
) -> Response {
    let receipts = service.receipts.clone();
    let saved = spawn_blocking(move || {
        receipts.record_created(id, intent, binding, session)?;
        receipts.mark_complete(id, intent, binding, session)
    })
    .await;
    match saved {
        Ok(Ok(())) => {
            service
                .updates
                .list_changed(crate::api::pins::Provider::Deepseek);
            accepted(id, session, false)
        }
        _ => unknown(id, false),
    }
}
