//! Original workbench upload URLs. The route fixes the provider, which
//! authorizes the current login and native binding around each file access.
use super::*;
use crate::uploads::{MAX_FILE_BYTES, MAX_THUMB_BYTES, UploadStore};

#[derive(Clone, Copy)]
enum Provider {
    Claude,
    Antigravity,
    DeepSeek,
}

pub(super) fn routes() -> Router<Shared> {
    let mut router = Router::new();
    for (name, provider) in [
        ("claude", Provider::Claude),
        ("antigravity", Provider::Antigravity),
        ("deepseek", Provider::DeepSeek),
    ] {
        let uploads = format!("/api/desktop-sessions/{name}/uploads");
        let routes = Router::new()
            .route(
                &uploads,
                post(upload).layer(DefaultBodyLimit::max(MAX_FILE_BYTES)),
            )
            .route(
                &format!("{uploads}/{{id}}/thumb"),
                post(thumbnail).layer(DefaultBodyLimit::max(MAX_THUMB_BYTES)),
            )
            .route(&format!("{uploads}/{{id}}/preview"), get(preview))
            .layer(Extension(provider));
        router = router.merge(routes);
    }
    router
}

impl Provider {
    async fn scoped<T: Send + 'static>(
        self,
        service: &Gateway,
        headers: &HeaderMap,
        session: &str,
        operation: impl FnOnce(UploadStore, Uuid) -> Result<T, String> + Send + 'static,
    ) -> Result<T, Response> {
        match self {
            Self::Claude => {
                claude_control::scoped_upload(service, headers, session, operation).await
            }
            Self::Antigravity => {
                antigravity::attachments::scoped(service, headers, session, operation).await
            }
            Self::DeepSeek => deepseek::scoped_upload(service, headers, session, operation).await,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Upload {
    session_id: String,
    id: Uuid,
    name: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Thumbnail {
    session_id: String,
    width: u32,
    height: u32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Preview {
    session_id: String,
    variant: Option<String>,
    download: Option<u8>,
}

async fn upload(
    State(service): State<Shared>,
    Extension(provider): Extension<Provider>,
    headers: HeaderMap,
    Query(query): Query<Upload>,
    body: Bytes,
) -> Result<Json<Value>, Response> {
    if matches!(provider, Provider::DeepSeek) && crate::uploads::image_type(&body).is_none() {
        return Err(error(
            StatusCode::BAD_REQUEST,
            "Harness 仅支持 PNG、JPEG、GIF 或 WebP 图片",
        ));
    }
    provider
        .scoped(
            &service,
            &headers,
            &query.session_id,
            move |store, scope| store.put(scope, query.id, &query.name, &body),
        )
        .await
        .map(Json)
}

async fn thumbnail(
    State(service): State<Shared>,
    Extension(provider): Extension<Provider>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    Query(query): Query<Thumbnail>,
    body: Bytes,
) -> Result<Json<Value>, Response> {
    provider
        .scoped(
            &service,
            &headers,
            &query.session_id,
            move |store, scope| store.set_thumbnail(scope, id, &body, query.width, query.height),
        )
        .await
        .map(Json)
}

async fn preview(
    State(service): State<Shared>,
    Extension(provider): Extension<Provider>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    Query(query): Query<Preview>,
) -> Result<Response, Response> {
    if !matches!(query.variant.as_deref(), None | Some("original" | "thumb"))
        || !matches!(query.download, None | Some(1))
    {
        return Err(error(StatusCode::BAD_REQUEST, "图片预览方式无效"));
    }
    let download = query.download.is_some();
    let original = download || query.variant.as_deref() == Some("original");
    let image = provider
        .scoped(
            &service,
            &headers,
            &query.session_id,
            move |store, scope| {
                store.preview(scope, id, if original { "original" } else { "thumb" })
            },
        )
        .await?;
    Ok(crate::api::attachment_preview_response(
        image, &headers, download,
    ))
}
