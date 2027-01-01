//! Local account panels expose only the two reads used by the workbench.
use super::{Shared, antigravity, deepseek, error};
use axum::{
    Extension, Router,
    extract::{Query, State},
    http::{HeaderMap, StatusCode},
    response::Response,
    routing::get,
};

#[derive(Clone, Copy)]
enum Provider {
    Antigravity,
    Deepseek,
}

pub(super) fn routes() -> Router<Shared> {
    let mut router = Router::new();
    for (name, provider) in [
        ("antigravity", Provider::Antigravity),
        ("deepseek", Provider::Deepseek),
    ] {
        let base = format!("/api/desktop-sessions/{name}");
        router = router
            .route(
                &format!("{base}/accounts"),
                get(panel).layer(Extension((provider, false))),
            )
            .route(
                &format!("{base}/account"),
                get(panel).layer(Extension((provider, true))),
            );
    }
    router
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ModelsQuery {
    refresh: Option<bool>,
}

async fn panel(
    State(service): State<Shared>,
    Extension((provider, models)): Extension<(Provider, bool)>,
    headers: HeaderMap,
    Query(query): Query<ModelsQuery>,
) -> Response {
    let denied = || error(StatusCode::FORBIDDEN, "客户端账号仅限本机管理入口读取");
    if !service.local_management {
        return denied();
    }
    let Some(owner) = service.auth.session_owner(&headers) else {
        return denied();
    };
    if !models && query.refresh.is_some() {
        return error(StatusCode::BAD_REQUEST, "账号列表不接受额外参数");
    }
    let response = match provider {
        Provider::Antigravity => {
            antigravity::account_panel(
                &service,
                owner.clone(),
                models.then_some(query.refresh.unwrap_or(false)),
            )
            .await
        }
        Provider::Deepseek => deepseek::account_panel(&service, models).await,
    };
    if service.auth.session_owner(&headers) != Some(owner) {
        return denied();
    }
    response
}
