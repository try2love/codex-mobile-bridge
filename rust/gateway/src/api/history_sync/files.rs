//! Markdown targets describe existing project files. Each click still uses the
//! authenticated workspace handler, including its own root and handle checks.
use super::{Gateway, Row, Source, digest};
use bridge_providers::workspace;
use serde_json::{Value, json};
use std::{collections::HashSet, path::Path};
use url::Url;

const MAX_LINKS: usize = 40;
const MAX_REFERENCE_BYTES: usize = 4096;
const MAX_PAGE_BYTES: usize = 32 * 1024;

fn destination(input: &str) -> Option<&str> {
    let input = input.trim_start();
    if let Some(inner) = input.strip_prefix('<') {
        let (target, rest) = inner.split_once('>')?;
        return rest.trim_start().starts_with(')').then_some(target);
    }
    let mut depth = 0;
    for (i, ch) in input.char_indices() {
        if i > MAX_REFERENCE_BYTES || ch.is_control() {
            return None;
        }
        match ch {
            '(' => depth += 1,
            ')' if depth == 0 => return Some(&input[..i]),
            ')' => depth -= 1,
            _ if ch.is_whitespace() => return None,
            _ => (),
        }
    }
    None
}

fn descriptor(root: &Path, cwd: &Path, reference: &str) -> Option<Value> {
    let target = if reference.starts_with("file:///") {
        let url = Url::parse(reference).ok()?;
        if url.host().is_some() || url.query().is_some() || url.fragment().is_some() {
            return None;
        }
        url.to_file_path().ok()?
    } else {
        let path = percent_encoding::percent_decode_str(reference)
            .decode_utf8()
            .ok()?;
        if path.starts_with("//") || path.contains("://") {
            return None;
        }
        Path::new(path.as_ref()).to_owned()
    };
    let target = target.strip_prefix(cwd).unwrap_or(&target);
    let info = workspace::linked_file_info(root, target)?;
    let path = info["path"].as_str()?;
    let image = workspace::web_image_mime(path).is_some()
        && info["size"].as_u64()? <= workspace::MAX_DOWNLOAD;
    Some(
        json!({"id":digest((reference, &path)), "scope":"project", "path":path,
        "reference":reference, "name":info["name"], "image":image}),
    )
}

pub(super) async fn attach(
    service: &Gateway,
    source: &Source,
    meta: &Value,
    rows: &[Row],
    page: &mut Value,
) {
    if !service.local_management || page.get("indexOnly").is_some() {
        return;
    }
    // Conditional responses omit saved text. Resolve links from the authorized
    // selection before consulting the client's cache, never from submitted paths.
    let selected: HashSet<_> = page["index"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| item["key"].as_str())
        .collect();
    let mut links = Vec::new();
    for row in rows.iter().filter(|row| row.data["role"] == "assistant") {
        let text = if page["key"] == row.key() {
            &page["text"]
        } else if selected.contains(row.key()) {
            &row.data["text"]
        } else {
            continue;
        };
        let text = text.as_str().unwrap_or_default();
        for (index, _) in text.match_indices("](") {
            if let Some(link) = destination(&text[index + 2..])
                && !link.is_empty()
                && link.len() <= MAX_REFERENCE_BYTES
                && !links.contains(&link)
            {
                links.push(link);
                if links.len() == MAX_LINKS {
                    break;
                }
            }
        }
        if links.len() == MAX_LINKS {
            break;
        }
    }
    if links.is_empty() {
        return;
    }
    let root = match source {
        Source::Codex {
            id, remote: None, ..
        } => crate::workspace::local_workspace_root(service, *id, None, Some("project")).await,
        Source::Claude {
            id, remote: None, ..
        } => crate::workspace::claude_workspace_root(service, id).await,
        Source::Deepseek { id, generation, .. } => {
            super::super::deepseek::workspace_root(service, id, *generation).await
        }
        Source::Antigravity { id, generation, .. } => {
            super::super::antigravity::workspace_root(service, id, *generation).await
        }
        Source::Zcode { id, generation, .. } => {
            super::super::zcode::workspace_root(service, id, *generation).await
        }
        _ => return,
    };
    let Ok(root) = root else { return };
    let Some(cwd) = meta["cwd"].as_str().map(std::path::PathBuf::from) else {
        return;
    };
    let links: Vec<_> = links.into_iter().map(str::to_owned).collect();
    let files = tokio::task::spawn_blocking(move || {
        // Windows may record an 8.3 name in the index. Only match that spelling
        // after checking that the current, authorized project is still the same.
        if !cwd.is_absolute() || cwd.canonicalize().ok().as_ref() != Some(&root) {
            return vec![];
        }
        let mut bytes = 0;
        links
            .into_iter()
            .filter_map(|link| descriptor(&root, &cwd, &link))
            .take_while(|file| {
                bytes += file.to_string().len();
                bytes <= MAX_PAGE_BYTES
            })
            .collect()
    })
    .await
    .unwrap_or_default();
    page["files"] = Value::Array(files);
}
