use serde::{Deserialize, Serialize};

pub const MAX_ATTACHMENT_BYTES: u64 = 20 * 1024 * 1024;

const IMAGE_MIMES: &[&str] = &["image/png", "image/jpeg", "image/webp", "image/gif"];

/// These slots describe the native composer, never permission to dispatch work.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ComposerCapabilities {
    pub models: bool,
    pub effort: bool,
    pub skills: bool,
    pub permissions: bool,
    pub attachments: bool,
    pub plan: bool,
    pub goal: bool,
}

impl Default for ComposerCapabilities {
    fn default() -> Self {
        Self {
            models: true,
            effort: true,
            skills: true,
            permissions: true,
            attachments: true,
            plan: true,
            goal: true,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ComposerPresentation {
    pub model_display_name: String,
    pub composer_capabilities: ComposerCapabilities,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
}

pub fn composer_presentation(model: Option<&str>, effort: Option<&str>) -> ComposerPresentation {
    let mut value = model.map(str::trim).unwrap_or_default().to_owned();
    if let Some(rest) = value.strip_prefix("custom:") {
        let parts: Vec<&str> = rest.split(':').collect();
        let joined = if parts.len() >= 3 && parts[0] == "builtin" {
            parts[2..].join(":")
        } else if parts.len() >= 2 {
            parts[1..].join(":")
        } else {
            String::new()
        };
        value = percent_decode_lossy(&joined);
    } else if let Some((_, rhs)) = value.split_once('/') {
        value = rhs.to_owned();
    }

    let (name, level) = match value.split_once('$') {
        Some((lhs, rhs)) if !lhs.is_empty() && !rhs.is_empty() => {
            (lhs.to_owned(), Some(rhs.to_owned()))
        }
        _ => (value, None),
    };

    let resolved_effort = match effort {
        Some(explicit) if !explicit.is_empty() => Some(explicit.to_owned()),
        _ => level,
    };

    ComposerPresentation {
        model_display_name: name,
        composer_capabilities: ComposerCapabilities::default(),
        effort: resolved_effort,
    }
}

fn percent_decode_lossy(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%'
            && index + 2 < bytes.len()
            && let (Some(high), Some(low)) = (hex_val(bytes[index + 1]), hex_val(bytes[index + 2]))
        {
            decoded.push((high << 4) | low);
            index += 3;
            continue;
        }
        decoded.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&decoded).into_owned()
}

fn hex_val(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeImageRef {
    #[serde(rename = "ref")]
    pub reference: String,
    pub mime: String,
    pub size: u64,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct SavedAttachment {
    pub name: String,
    #[serde(default)]
    pub mime: Option<String>,
    #[serde(default)]
    pub size: Option<i64>,
    #[serde(rename = "type", default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(
        rename = "_sourceCommand",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub source_command: Option<String>,
    #[serde(
        rename = "_nativeImage",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub native_image: Option<NativeImageRef>,
}

/// Parse `zcode-artifact://(sess_[0-9a-f-]{36})/(tool-result-[0-9a-f-]{36})` strictly.
pub fn parse_artifact_reference(reference: &str) -> Option<(&str, &str)> {
    let rest = reference.strip_prefix("zcode-artifact://")?;
    let (session_id, artifact_id) = rest.split_once('/')?;
    if !valid_prefixed_lower_hex_id(session_id, "sess_", 36)
        || !valid_prefixed_lower_hex_id(artifact_id, "tool-result-", 36)
    {
        return None;
    }
    Some((session_id, artifact_id))
}

fn valid_prefixed_lower_hex_id(value: &str, prefix: &str, tail_len: usize) -> bool {
    let Some(tail) = value.strip_prefix(prefix) else {
        return false;
    };
    tail.len() == tail_len
        && tail
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte) || byte == b'-')
}

pub fn map_attachments(
    session_id: &str,
    items: &[serde_json::Value],
    source_command: Option<&str>,
) -> Vec<SavedAttachment> {
    let mut result = Vec::new();
    let command = source_command
        .filter(|cmd| !cmd.is_empty())
        .map(str::to_owned);
    for item in items {
        let Some(object) = item.as_object() else {
            continue;
        };
        let Some(file_name) = object.get("fileName").and_then(serde_json::Value::as_str) else {
            continue;
        };
        let reference = object.get("ref").and_then(serde_json::Value::as_str);
        let mime = object
            .get("mime")
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned);
        let size = object.get("bytes").and_then(exact_json_integer);
        let mut native_image = None;
        let mut kind = None;
        if let (Some(ref_str), Some(mime_str), Some(raw_size)) = (reference, mime.as_deref(), size)
            && raw_size > 0
            && (raw_size as u64) <= MAX_ATTACHMENT_BYTES
            && IMAGE_MIMES.contains(&mime_str)
            && let Some((artifact_sid, _)) = parse_artifact_reference(ref_str)
            && artifact_sid == session_id
        {
            kind = Some("image".to_owned());
            native_image = Some(NativeImageRef {
                reference: ref_str.to_owned(),
                mime: mime_str.to_owned(),
                size: raw_size as u64,
            });
        }

        result.push(SavedAttachment {
            name: file_name.to_owned(),
            mime,
            size,
            kind,
            source_command: command.clone(),
            native_image,
        });
    }
    result
}

fn exact_json_integer(value: &serde_json::Value) -> Option<i64> {
    // Reject booleans and floats, matching Python `type(size) is int`.
    value.as_i64()
}

pub fn valid_image_source(session_id: &str, source: &NativeImageRef) -> Option<String> {
    if !IMAGE_MIMES.contains(&source.mime.as_str())
        || source.size == 0
        || source.size > MAX_ATTACHMENT_BYTES
    {
        return None;
    }
    let (artifact_sid, artifact_id) = parse_artifact_reference(&source.reference)?;
    if artifact_sid != session_id {
        return None;
    }
    Some(artifact_id.to_owned())
}

#[cfg(test)]
mod tests {
    use super::{
        ComposerCapabilities, MAX_ATTACHMENT_BYTES, NativeImageRef, composer_presentation,
        map_attachments, parse_artifact_reference, valid_image_source,
    };
    use serde_json::json;

    #[test]
    fn composer_presentation_preserves_display_boundaries_and_effort_precedence() {
        for (model, explicit_effort, expected_display, expected_effort) in [
            (
                Some("account:zai-start-plan/GLM-5.3-Flash$low"),
                None,
                "GLM-5.3-Flash",
                Some("low"),
            ),
            (
                Some("api:fixture/team/model$high"),
                None,
                "team/model",
                Some("high"),
            ),
            (
                Some("custom:api%3Afixture:team%2Fmodel"),
                None,
                "team/model",
                None,
            ),
            (
                Some("custom:builtin:provider:GLM%2F5$medium"),
                None,
                "GLM/5",
                Some("medium"),
            ),
            (Some("custom:builtin:only-two"), None, "only-two", None),
            (Some("  Flash  "), None, "Flash", None),
            (Some("Flash$"), None, "Flash$", None),
            (Some("$low"), None, "$low", None),
            (
                Some("account:zai/GLM-5$low"),
                Some("high"),
                "GLM-5",
                Some("high"),
            ),
            (None, Some("medium"), "", Some("medium")),
        ] {
            let presentation = composer_presentation(model, explicit_effort);
            assert_eq!(
                presentation.model_display_name, expected_display,
                "{model:?}"
            );
            assert_eq!(presentation.effort.as_deref(), expected_effort, "{model:?}");
            assert_eq!(
                presentation.composer_capabilities,
                ComposerCapabilities::default()
            );
        }
    }

    #[test]
    fn artifact_attachments_bind_only_exact_same_session_bounded_images() {
        let sid = "sess_00000000-0000-4000-a000-000000000001";
        let artifact = "tool-result-00000000-0000-4000-a000-000000000002";
        let valid_ref = format!("zcode-artifact://{sid}/{artifact}");
        assert_eq!(parse_artifact_reference(&valid_ref), Some((sid, artifact)));
        assert!(parse_artifact_reference("zcode-artifact://sess_short/tool-result-1").is_none());
        assert!(parse_artifact_reference(&format!("{valid_ref}/extra")).is_none());

        let mapped = map_attachments(
            sid,
            &[
                json!({
                    "fileName": "icon.png",
                    "mime": "image/png",
                    "bytes": 68,
                    "ref": valid_ref,
                }),
                json!({
                    "fileName": "foreign.png",
                    "mime": "image/png",
                    "bytes": 68,
                    "ref": "zcode-artifact://sess_00000000-0000-4000-a000-000000000099/tool-result-00000000-0000-4000-a000-000000000002",
                }),
                json!({
                    "fileName": "svg.svg",
                    "mime": "image/svg+xml",
                    "bytes": 68,
                    "ref": valid_ref,
                }),
                json!({
                    "fileName": "oversized.png",
                    "mime": "image/png",
                    "bytes": MAX_ATTACHMENT_BYTES + 1,
                    "ref": valid_ref,
                }),
                json!({"notFileName": 1}),
            ],
            Some("cmd-1"),
        );

        assert_eq!(mapped.len(), 4);
        assert_eq!(mapped[0].kind.as_deref(), Some("image"));
        assert_eq!(mapped[0].source_command.as_deref(), Some("cmd-1"));
        assert_eq!(
            mapped[0].native_image,
            Some(NativeImageRef {
                reference: valid_ref.clone(),
                mime: "image/png".into(),
                size: 68,
            })
        );
        for non_image in &mapped[1..] {
            assert!(non_image.kind.is_none());
            assert!(non_image.native_image.is_none());
        }

        let source = mapped[0].native_image.as_ref().unwrap();
        assert_eq!(valid_image_source(sid, source).as_deref(), Some(artifact));
        assert!(valid_image_source("sess_00000000-0000-4000-a000-000000000099", source).is_none());
    }
}
