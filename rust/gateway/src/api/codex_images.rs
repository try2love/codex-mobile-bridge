//! The registry holds only signed row locators. A request must still find the
//! same native record and image block in this thread's current rollout.
use super::{Gateway, Shared, error, local_history};
use crate::uploads::image_type;
use anyhow::{Context, Result, ensure};
use axum::{
    extract::{Path, Query, State},
    http::StatusCode,
    response::Response,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use bridge_codex::{HistoryDetail, HistoryRow, ImageLocator};
use bridge_domain::HistoryImage;
use bridge_providers::workspace;
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use uuid::Uuid;

pub(crate) type Images = local_history::Images<ImageLocator>;

fn attachments(
    service: &Gateway,
    thread: Uuid,
    key: &str,
    version: &str,
    cursor: &str,
    images: &[HistoryImage],
) -> Vec<Value> {
    if images.is_empty() || !crate::workspace::local_access(service) {
        return vec![];
    }
    let mut references = Vec::new();
    let mut result = Vec::new();
    for (index, image) in images.iter().enumerate() {
        let mut item = match image {
            HistoryImage::File { path, upload_only } => {
                // Upload paths can have a Windows verbatim drive prefix. Never
                // let an unregistered path into the private upload directory.
                let local = path.strip_prefix(r"\\?\").unwrap_or(path);
                let Some(target) = workspace::native_image_path(local, &service.profile_root)
                else {
                    if let Some(upload) = service.uploads.image_for_path(thread, path) {
                        result.push(upload);
                    }
                    continue;
                };
                if *upload_only {
                    continue;
                }
                let name = target
                    .file_name()
                    .and_then(|s| s.to_str())
                    .filter(|s| s.len() <= 512)
                    .unwrap_or("图片");
                json!({"type":"localImage", "name":name})
            }
            HistoryImage::Inline { mime, tool } => {
                let kind = if *tool { "toolImage" } else { "image" };
                json!({"type":kind, "mime":mime, "name":format!("Image {}", index + 1)})
            }
        };
        let identity = serde_json::to_vec(&(thread, key, version, index)).unwrap();
        let id = hex::encode(Sha256::digest(identity));
        item["desktopId"] = json!(id);
        result.push(item);
        references.push((
            id,
            ImageLocator {
                cursor: cursor.into(),
                version: version.into(),
                index,
            },
        ));
    }
    service
        .codex_images
        .remember(service.instance, &thread.to_string(), references);
    result
}

pub(super) fn project(service: &Gateway, thread: Uuid, row: &HistoryRow, data: &mut Value) {
    if row.images.is_empty() {
        return;
    }
    // Refresh signed locators even for cached bodies after an append. Process
    // descriptors are released only when the authenticated detail is read.
    let items = attachments(
        service,
        thread,
        &row.key,
        &row.version,
        &row.cursor,
        &row.images,
    );
    if data["role"] == "user" || data["kind"] == "imageGeneration" {
        data["attachments"] = Value::Array(items);
    }
}

pub(super) fn detail(
    service: &Gateway,
    thread: Uuid,
    cursor: &str,
    detail: &HistoryDetail,
    data: &mut Value,
) {
    if !detail.images.is_empty() {
        data["attachments"] = Value::Array(attachments(
            service,
            thread,
            &detail.key,
            &detail.version,
            cursor,
            &detail.images,
        ));
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ImageQuery {
    host: Option<String>,
    entry: Option<String>,
    download: Option<u8>,
    variant: Option<String>,
}

pub(super) async fn image(
    State(service): State<Shared>,
    Path((thread, id)): Path<(Uuid, String)>,
    Query(query): Query<ImageQuery>,
) -> Response {
    if !matches!(query.host.as_deref(), None | Some("local"))
        || !matches!(query.entry.as_deref(), None | Some("desktop"))
        || !matches!(query.download, None | Some(1))
        || !matches!(query.variant.as_deref(), None | Some("original"))
        || id.len() != 64
        || !id.bytes().all(|c| c.is_ascii_hexdigit())
    {
        return error(StatusCode::BAD_REQUEST, "图片附件地址无效");
    }
    let missing = || error(StatusCode::NOT_FOUND, "图片引用已失效");
    if !crate::workspace::local_access(&service) {
        return missing();
    }
    let Some(source) = service
        .codex_images
        .get(service.instance, &thread.to_string(), &id)
    else {
        return missing();
    };
    let private = service.profile_root.clone();
    let cursor = source.cursor.clone();
    let result = service
        .codex
        .history_image(thread, source, move |image, encoded| -> Result<_> {
            let bytes = match image {
                HistoryImage::File {
                    path,
                    upload_only: false,
                } => {
                    let path = workspace::native_image_path(
                        path.strip_prefix(r"\\?\").unwrap_or(path),
                        &private,
                    )
                    .context("图片路径无效")?;
                    workspace::native_image_bytes(&path, &private).map_err(anyhow::Error::msg)?
                }
                HistoryImage::File {
                    upload_only: true, ..
                } => anyhow::bail!("无上传记录"),
                HistoryImage::Inline { .. } => {
                    STANDARD.decode(encoded.context("图片内容不可用")?)?
                }
            };
            let mime = image_type(&bytes).context("图片格式无效")?;
            if let HistoryImage::Inline {
                mime: Some(expected),
                ..
            } = image
            {
                ensure!(expected == mime, "图片类型已变化");
            }
            Ok((mime, bytes))
        })
        .await;
    match result {
        Ok((mime, bytes))
            if crate::workspace::local_access(&service)
                && service
                    .codex_images
                    .get(service.instance, &thread.to_string(), &id)
                    .is_some_and(|current| current.cursor == cursor) =>
        {
            local_history::image_response(mime, bytes, query.download.is_some())
        }
        _ => missing(),
    }
}
