//! Local Harness credentials v1. Only the API reference is editable. Keep the
//! rest of the native document byte-for-byte, including other login routes.
use anyhow::{Context, Result, ensure};
use serde_json::value::RawValue;
use std::{
    collections::{HashMap, HashSet},
    ops::Range,
};
use zeroize::Zeroizing;

const API_REF: &str = "DEEPSEEK_API_KEY";
const INVALID: &str = "Harness 凭据格式无法识别";
pub const MAX_BYTES: usize = 1024 * 1024;

pub struct ApiSlot<'a> {
    source: &'a str,
    range: Range<usize>,
    prefix: String,
    suffix: &'static str,
    pub key: Option<Zeroizing<String>>,
}

impl<'a> ApiSlot<'a> {
    pub fn read(bytes: &'a [u8]) -> Result<Self> {
        ensure!(bytes.len() <= MAX_BYTES, "Harness 凭据文件过大");
        let text = std::str::from_utf8(bytes).map_err(|_| anyhow::anyhow!(INVALID))?;
        if text.trim_start().starts_with('{') || text.trim().is_empty() {
            Self::json(text)
        } else {
            Self::yaml(text)
        }
    }

    pub fn with_key(&self, key: &str) -> Result<Zeroizing<Vec<u8>>> {
        ensure!(
            !key.is_empty() && key.len() <= 8192 && key.bytes().all(|b| (0x21..=0x7e).contains(&b)),
            "无效的 API Key"
        );
        let mut next = Zeroizing::new(Vec::with_capacity(self.source.len() + key.len() * 2 + 128));
        next.extend_from_slice(&self.source.as_bytes()[..self.range.start]);
        next.extend_from_slice(self.prefix.as_bytes());
        serde_json::to_writer(&mut *next, key)?;
        next.extend_from_slice(self.suffix.as_bytes());
        next.extend_from_slice(&self.source.as_bytes()[self.range.end..]);
        let verified = ApiSlot::read(&next)?;
        ensure!(
            verified
                .key
                .as_ref()
                .is_some_and(|saved| saved.as_str() == key),
            "Harness 凭据校验失败"
        );
        Ok(next)
    }

    fn json(source: &'a str) -> Result<Self> {
        if source.trim().is_empty() {
            return Ok(Self {
                source,
                range: 0..source.len(),
                prefix: r#"{"version":1,"refs":{"DEEPSEEK_API_KEY":"#.into(),
                suffix: "},\"records\":{}}\n",
                key: None,
            });
        }
        let root = object(source)?;
        ensure!(
            root.keys()
                .all(|k| matches!(k.as_str(), "version" | "refs" | "records"))
                && root.get("version").is_some_and(|v| v.get() == "1"),
            INVALID
        );
        if let Some(records) = root.get("records").filter(|v| v.get() != "null") {
            object(records.get())?;
        }
        let Some(section) = root.get("refs") else {
            let end = source.trim_end().len() - 1;
            return Ok(Self {
                source,
                range: end..end,
                prefix: r#","refs":{"DEEPSEEK_API_KEY":"#.into(),
                suffix: "}",
                key: None,
            });
        };
        if section.get() == "null" {
            return Ok(Self {
                source,
                range: span(source, section.get()),
                prefix: r#"{"DEEPSEEK_API_KEY":"#.into(),
                suffix: "}",
                key: None,
            });
        }
        let refs = object(section.get())?;
        let end = span(source, section.get()).end - 1;
        let mut slot = Self {
            source,
            range: end..end,
            prefix: format!("{}\"{API_REF}\":", if refs.is_empty() { "" } else { "," }),
            suffix: "",
            key: None,
        };
        for (name, value) in refs {
            let key = Zeroizing::new(
                serde_json::from_str::<String>(value.get())
                    .map_err(|_| anyhow::anyhow!(INVALID))?,
            );
            ensure!(!key.trim().is_empty(), INVALID);
            if name == API_REF {
                slot.key = Some(key);
                slot.range = span(source, value.get());
                slot.prefix.clear();
            }
        }
        Ok(slot)
    }

    fn yaml(source: &'a str) -> Result<Self> {
        let newline = if source.contains("\r\n") {
            "\r\n"
        } else {
            "\n"
        };
        let separator = if source.ends_with('\n') { "" } else { newline };
        let mut slot = Self {
            source,
            range: source.len()..source.len(),
            prefix: format!("{separator}refs:{newline}  {API_REF}: "),
            suffix: newline,
            key: None,
        };
        let mut levels = vec![HashSet::new()];
        let mut in_refs = false;
        let mut offset = 0;
        for line in source.split_inclusive('\n') {
            let start = offset;
            offset += line.len();
            let row = line.trim_end_matches('\n').trim_end_matches('\r');
            ensure!(!row.contains(['\r', '\t', '\0']), INVALID);
            if row.trim().is_empty() || row.trim_start().starts_with('#') {
                continue;
            }
            let content = row.trim_start_matches(' ');
            let spaces = row.len() - content.len();
            let depth = spaces / 2;
            ensure!(
                spaces.is_multiple_of(2) && depth < levels.len() && depth <= 32,
                INVALID
            );
            levels.truncate(depth + 1);
            let (name, value) = content.split_once(':').context(INVALID)?;
            let after_colon = start + spaces + name.len() + 1;
            let name = scalar(name.trim())?;
            ensure!(
                !name.is_empty() && levels[depth].insert(name.clone()),
                INVALID
            );
            ensure!(value.is_empty() || value.starts_with(' '), INVALID);
            let value = value.trim();
            let block = value.is_empty();
            if depth == 0 {
                in_refs = name == "refs";
                match name.as_str() {
                    "version" => ensure!(value == "1", INVALID),
                    "records" | "refs" => {
                        ensure!(
                            block
                                || matches!(value, "~" | "null")
                                || value
                                    .strip_prefix('{')
                                    .and_then(|s| s.strip_suffix('}'))
                                    .is_some_and(|s| s.trim().is_empty()),
                            INVALID
                        );
                        if in_refs {
                            slot.range = after_colon..offset;
                            slot.prefix = format!("{newline}  {API_REF}: ");
                        }
                    }
                    _ => anyhow::bail!(INVALID),
                }
            } else if in_refs {
                ensure!(depth == 1 && !block, INVALID);
                let key = Zeroizing::new(scalar(value)?);
                ensure!(!key.trim().is_empty(), INVALID);
                if name == API_REF {
                    slot.key = Some(key);
                    slot.range = span(source, value);
                    slot.prefix.clear();
                    slot.suffix = "";
                }
            } else if !block {
                // Records may contain plain numeric and boolean scalars. Do not
                // interpret or re-serialize any part of an unrelated grant.
                ensure!(
                    matches!(value, "{}" | "{ }")
                        || !value.starts_with(['&', '*', '!', '|', '>', '{', '[']),
                    INVALID
                );
            }
            if block {
                levels.push(HashSet::new());
            }
        }
        ensure!(levels[0].contains("version"), INVALID);
        Ok(slot)
    }
}

fn scalar(text: &str) -> Result<String> {
    if text.starts_with('"') {
        return serde_json::from_str(text).map_err(|_| anyhow::anyhow!(INVALID));
    }
    if let Some(quoted) = text.strip_prefix('\'') {
        let inner = quoted.strip_suffix('\'').context(INVALID)?;
        ensure!(!inner.replace("''", "").contains('\''), INVALID);
        return Ok(inner.replace("''", "'"));
    }
    ensure!(
        !text.is_empty()
            && !text.starts_with(['&', '*', '!', '|', '>', '{', '[', '#', '%', '@', '-', '?'])
            && !text.contains(" #")
            && !text.contains(": ")
            && !text.bytes().all(|b| b.is_ascii_digit())
            && !matches!(text, "<<" | "~" | "null" | "true" | "false"),
        INVALID
    );
    Ok(text.to_owned())
}

// Both YAML slices and borrowed RawValue slices refer to the input buffer.
fn span(source: &str, field: &str) -> Range<usize> {
    let offset = field.as_ptr() as usize - source.as_ptr() as usize;
    offset..offset + field.len()
}

fn object(text: &str) -> Result<HashMap<String, &RawValue>> {
    crate::unique_json_object(text).map_err(|_| anyhow::anyhow!(INVALID))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn api_edit_preserves_other_routes_and_comments_exactly() -> Result<()> {
        for newline in ["\n", "\r\n"] {
            let tail = format!(
                "# official{newline}records:{newline}  account/default:{newline}    n: 1.2300{newline}"
            );
            for empty in ["{}", "{ }", "~", "null", ""] {
                let input = format!("version: 1{newline}refs: {empty}{newline}{tail}");
                let slot = ApiSlot::read(input.as_bytes())?;
                assert!(slot.key.is_none());
                let next = slot.with_key("first")?;
                let expected = format!(
                    "version: 1{newline}refs:{newline}  {API_REF}: \"first\"{newline}{tail}"
                );
                assert_eq!(next.as_slice(), expected.as_bytes());
            }
            let source = format!(
                "version: 1{newline}refs:{newline}  OTHER: 'untouched'{newline}  '{API_REF}': 'old'  {newline}{tail}"
            );
            let slot = ApiSlot::read(source.as_bytes())?;
            assert_eq!(slot.key.as_ref().unwrap().as_str(), "old");
            let next = slot.with_key("a\"b\\c")?;
            assert_eq!(
                next.as_slice(),
                source.replace("'old'", r#""a\"b\\c""#).as_bytes()
            );
        }
        Ok(())
    }

    #[test]
    fn edits_json_by_range_and_creates_absent_api_sections() -> Result<()> {
        for input in [
            "",
            "version: 1",
            r#"{"version":1}"#,
            r#"{"version":1,"refs":null}"#,
            r#"{"version":1,"refs":{}}"#,
        ] {
            let next = ApiSlot::read(input.as_bytes())?.with_key("new")?;
            assert_eq!(ApiSlot::read(&next)?.key.unwrap().as_str(), "new");
        }
        let original = r#"{ "version":1, "refs":{"other":"original", "DEEPSEEK_API_KEY":"old"}, "records":{"x": {"v": 1.2300}} }"#;
        let next = ApiSlot::read(original.as_bytes())?.with_key("new")?;
        assert_eq!(next.as_slice(), original.replace("old", "new").as_bytes());
        Ok(())
    }

    #[test]
    fn rejects_ambiguous_or_unsupported_credential_documents() {
        for text in [
            "version: 1\nrefs:\n  X: secret\n  'X': secret\n",
            "version: 1\nrecords: !!js secret",
            "version: 1\nrefs: {}\n  X: secret\n",
            "version: 1\nrefs:\n  <<: *secret",
            "version: 1\nrefs:\n  X: &secret",
            "version: 1\nrefs:\n    X: secret",
            r#"{"version":1,"refs":{"X":"a","X":"secret"}}"#,
            r#"{"version":1,"version":1}"#,
            r#"{"version":2,"refs":{}}"#,
            r#"{"version":1,"records":[]}"#,
        ] {
            let error = ApiSlot::read(text.as_bytes())
                .err()
                .expect("document accepted");
            assert!(!format!("{error:#}").contains("secret"));
        }
    }
}
