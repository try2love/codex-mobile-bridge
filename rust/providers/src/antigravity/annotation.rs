use super::{checked_bytes, present};
use anyhow::{Result, ensure};
use std::path::Path;

// Only top-level title and archived belong to this conversation. Nested
// messages and text inside quoted strings cannot override them.
pub(super) fn read(root: &Path, cid: &str) -> Result<(Option<String>, Option<bool>)> {
    let relative = format!("annotations/{cid}.pbtxt");
    if !present(&root.join("annotations"), true)? || !present(&root.join(&relative), false)? {
        return Ok((None, None));
    }
    let bytes = checked_bytes(root, &relative, 65536)?;
    let mut text = std::str::from_utf8(&bytes)?;
    let mut title = None;
    let mut depth = 0u32;
    let mut archived = false;
    let mut key = "";
    while !text.is_empty() {
        text = text.trim_start();
        if text.starts_with('#') || text.starts_with("//") {
            text = text.split_once('\n').map_or("", |(_, tail)| tail);
            continue;
        }
        let Some(ch) = text.chars().next() else { break };
        match ch {
            '{' | '<' | '[' => {
                depth += 1;
                key = "";
            }
            '}' | '>' | ']' => {
                ensure!(depth > 0, "注释格式无效");
                depth -= 1;
                key = "";
            }
            '"' | '\'' => {
                let mut escaped = false;
                let end = text[1..].char_indices().find_map(|(i, c)| {
                    if escaped {
                        escaped = false;
                        None
                    } else if c == '\\' {
                        escaped = true;
                        None
                    } else if c == ch {
                        Some(i + 1)
                    } else {
                        None
                    }
                });
                let Some(end) = end else {
                    anyhow::bail!("注释字符串未结束")
                };
                if key == "title" && depth == 0 {
                    title = serde_json::from_str::<String>(&text[..=end]).ok();
                }
                text = &text[end + 1..];
                key = "";
                continue;
            }
            ':' | ',' | ';' => {}
            _ if ch.is_ascii_alphanumeric() || ch == '_' => {
                let end = text
                    .find(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                    .unwrap_or(text.len());
                let token = &text[..end];
                text = &text[end..];
                if depth == 0 && key == "archived" {
                    archived = match token {
                        "true" | "1" => true,
                        "false" | "0" => false,
                        _ => anyhow::bail!("归档标记无效"),
                    };
                    key = "";
                } else {
                    key = token
                }
                continue;
            }
            _ => {
                key = "";
            }
        }
        text = &text[ch.len_utf8()..];
    }
    ensure!(depth == 0, "注释格式无效");
    Ok((title, Some(archived)))
}
