//! Read only explicit native media blocks. A URL or a path in tool text never
//! grants file access. Encoded bytes live only as long as the checked record.
use bridge_domain::HistoryImage;
use serde_json::Value;

const MAX_IMAGES: usize = 10;

pub(super) struct Part<'a> {
    pub image: HistoryImage,
    pub encoded: Option<&'a str>,
}

fn file(path: &Value, upload_only: bool) -> Option<Part<'_>> {
    let path = path.as_str()?;
    if path.trim().is_empty() || path.len() > 32768 || path.chars().any(char::is_control) {
        return None;
    }
    Some(Part {
        image: HistoryImage::File {
            path: path.to_owned(),
            upload_only,
        },
        encoded: None,
    })
}

fn inline<'a>(mime: Option<&str>, data: &'a str, tool: bool) -> Option<Part<'a>> {
    if data.is_empty()
        || !matches!(
            mime,
            None | Some("image/png" | "image/jpeg" | "image/gif" | "image/webp")
        )
    {
        return None;
    }
    Some(Part {
        image: HistoryImage::Inline {
            mime: mime.map(str::to_owned),
            tool,
        },
        encoded: Some(data),
    })
}

fn block(value: &Value, tool: bool) -> Option<Part<'_>> {
    let kind = value["type"].as_str()?;
    if !tool && matches!(kind, "localImage" | "image") && value.get("path").is_some() {
        return file(&value["path"], kind == "image");
    }
    if !matches!(
        kind,
        "image" | "image_url" | "input_image" | "inputImage" | "output_image"
    ) {
        return None;
    }
    if let Some(data) = value["data"].as_str() {
        let mime = value["mimeType"]
            .as_str()
            .or_else(|| value["mime_type"].as_str())?;
        return inline(Some(mime), data, tool);
    }
    let url = value
        .get("image_url")
        .or_else(|| value.get("imageUrl"))
        .or_else(|| value.get("url"))?;
    let url = url.as_str().or_else(|| url["url"].as_str())?;
    let (mime, data) = url.strip_prefix("data:")?.split_once(";base64,")?;
    inline(Some(mime), data, tool)
}

pub(super) fn parts(payload: &Value) -> Vec<Part<'_>> {
    let (content, tool) = match payload["type"].as_str() {
        Some("ImageView") => return file(&payload["path"], false).into_iter().collect(),
        Some("imageGeneration") if payload["status"] == "completed" => {
            return payload["result"]
                .as_str()
                .and_then(|data| inline(None, data, true))
                .into_iter()
                .collect();
        }
        Some("message") if payload["role"] == "user" => (&payload["content"], false),
        Some("mcpToolCall" | "dynamicToolCall") => {
            let result = payload.get("result").unwrap_or(payload);
            (
                result
                    .get("content")
                    .or_else(|| result.get("contentItems"))
                    .unwrap_or(result),
                true,
            )
        }
        _ => return Vec::new(),
    };
    match content {
        Value::Array(parts) => parts
            .iter()
            .take(4096)
            .filter_map(|part| block(part, tool))
            .take(MAX_IMAGES)
            .collect(),
        _ => block(content, tool).into_iter().collect(),
    }
}

pub(super) fn references(payload: &Value) -> Vec<HistoryImage> {
    parts(payload).into_iter().map(|part| part.image).collect()
}
