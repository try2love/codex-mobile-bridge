//! Platform-independent terminal stream and draft handling. A cursor counts Unicode
//! scalar values, while the browser's draft selection uses UTF-16 code units.
use crate::workspace;
use anyhow::{Result, bail, ensure};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{collections::HashMap, path::Path};
#[cfg(target_os = "linux")]
pub mod pty;

const MAX_OUTPUT: usize = 512 * 1024;
const MAX_INPUT: usize = 16 * 1024;
const MAX_INPUTS: usize = 65_536;
const MAX_DRAFT: usize = 4096;
const MAX_CANDIDATES: usize = 80;

pub fn validate_dimensions(cols: u16, rows: u16) -> Result<()> {
    ensure!(
        (2..=500).contains(&cols) && (2..=300).contains(&rows),
        "无效终端尺寸"
    );
    Ok(())
}

#[derive(Default)]
pub struct Output {
    text: String,
    pending: Vec<u8>,
    start: u64,
    cursor: u64,
}

impl Output {
    pub fn reset(&mut self, text: &str, cursor: u64) -> Result<()> {
        let count = text.chars().count() as u64;
        ensure!(
            text.len() <= MAX_OUTPUT && count <= cursor,
            "无效终端输出游标"
        );
        self.text = text.to_owned();
        self.pending.clear();
        self.start = cursor - count;
        self.cursor = cursor;
        Ok(())
    }
    pub fn append(&mut self, bytes: &[u8]) {
        self.pending.extend_from_slice(bytes);
        let mut consumed = 0;
        for chunk in self.pending.utf8_chunks() {
            self.text.push_str(chunk.valid());
            self.cursor += chunk.valid().chars().count() as u64;
            consumed += chunk.valid().len();
            if !chunk.invalid().is_empty() {
                // A character may straddle two reads from the same PTY.
                if std::str::from_utf8(&self.pending[consumed..])
                    .is_err_and(|error| error.error_len().is_none())
                {
                    break;
                }
                self.text.push(char::REPLACEMENT_CHARACTER);
                self.cursor += 1;
                consumed += chunk.invalid().len();
            }
        }
        self.pending.drain(..consumed);
        if self.text.len() > MAX_OUTPUT {
            let cut = self.text.ceil_char_boundary(self.text.len() - MAX_OUTPUT);
            self.start += self.text[..cut].chars().count() as u64;
            self.text.drain(..cut);
        }
    }

    pub fn finish(&mut self) {
        if !self.pending.is_empty() {
            self.pending.clear();
            self.append(char::REPLACEMENT_CHARACTER.to_string().as_bytes());
        }
    }

    pub fn cursor(&self) -> u64 {
        self.cursor
    }

    pub fn read(&self, after: u64) -> Value {
        self.read_chunk(after, u64::MAX)
    }

    pub fn read_chunk(&self, after: u64, limit: u64) -> Value {
        let reset = !(self.start..=self.cursor).contains(&after);
        let offset = if reset {
            0
        } else {
            (after - self.start) as usize
        };
        let output = if offset == 0 {
            self.text.as_str()
        } else if after == self.cursor {
            ""
        } else {
            self.text
                .char_indices()
                .nth(offset)
                .map_or("", |(i, _)| &self.text[i..])
        };
        let cursor = self
            .cursor
            .min((self.start + offset as u64).saturating_add(limit));
        let output = if cursor < self.cursor {
            &output[..output.char_indices().nth(limit as usize).unwrap().0]
        } else {
            output
        };
        json!({"output":output, "cursor":cursor, "reset":reset, "truncated":self.start > 0})
    }
}

#[derive(Default)]
pub struct InputReceipts(HashMap<u128, ([u8; 32], bool)>);

impl InputReceipts {
    // Reserve before the first byte. A partial I/O error is never replayable.
    pub fn write(
        &mut self,
        id: u128,
        data: &str,
        send: impl FnOnce(&[u8]) -> Result<()>,
    ) -> Result<()> {
        ensure!(
            id != 0 && !data.is_empty() && data.len() <= MAX_INPUT,
            "无效终端输入"
        );
        let digest = Sha256::digest(data.as_bytes()).into();
        if let Some((original, accepted)) = self.0.get(&id) {
            ensure!(original == &digest, "输入编号已用于其他内容");
            ensure!(*accepted, "输入结果未确认，请检查终端");
            return Ok(());
        }
        ensure!(self.0.len() < MAX_INPUTS, "终端输入记录已满，请打开新终端");
        let receipt = self.0.entry(id).or_insert((digest, false));
        send(data.as_bytes())?;
        receipt.1 = true;
        Ok(())
    }
}

fn token(text: &str, cursor: usize) -> Result<(usize, usize, String)> {
    let mut start = 0;
    let mut quote = None;
    let mut escaped = false;
    let mut prefix = String::new();
    let mut end = None;
    for (index, ch) in text.char_indices() {
        if escaped {
            escaped = false;
        } else if ch == '\\' && quote != Some('\'') {
            escaped = true;
            ensure!(index + 1 != cursor, "路径末尾的转义尚未完成");
            continue;
        } else if matches!(ch, '\'' | '"') && (quote.is_none() || quote == Some(ch)) {
            quote = if quote.is_none() { Some(ch) } else { None };
            continue;
        } else if quote != Some('\'') && "$\x60*?[]{};|&<>()".contains(ch) {
            bail!("此命令包含暂不支持的 shell 展开或操作符");
        } else if quote.is_none() && ch.is_whitespace() {
            if index < cursor {
                start = index + ch.len_utf8();
                prefix.clear();
            } else {
                end.get_or_insert(index);
            }
            continue;
        }
        if index < cursor {
            prefix.push(ch);
        }
    }
    ensure!(!escaped, "路径末尾的转义尚未完成");
    Ok((start, end.unwrap_or(text.len()), prefix))
}

fn quote_path(raw: &str) -> String {
    if raw
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || b"_./-+".contains(&byte))
    {
        raw.to_owned()
    } else {
        format!("'{}'", raw.replace('\'', "'\"'\"'"))
    }
}

/// Only suggest project-relative paths. Neither the draft nor its tokens are executed.
pub fn complete_path(cwd: &Path, text: &str, selection_start: usize) -> Result<Value> {
    ensure!(
        text.chars().count() <= MAX_DRAFT && !text.chars().any(char::is_control),
        "仅支持最多 4096 字符的单行终端草稿"
    );
    let mut units = 0;
    let mut cursor = 0;
    for ch in text.chars() {
        if units >= selection_start {
            break;
        }
        units += ch.len_utf16();
        cursor += ch.len_utf8();
    }
    ensure!(units == selection_start, "无效光标位置");
    let (start, end, typed) = token(text, cursor)?;
    ensure!(!typed.starts_with(['/', '~']), "仅支持当前项目路径");
    let (head, prefix) = typed.split_at(typed.rfind('/').map_or(0, |index| index + 1));
    let directory = head
        .strip_prefix("./")
        .unwrap_or(head)
        .strip_suffix('/')
        .unwrap_or(head.strip_prefix("./").unwrap_or(head));
    let listing =
        workspace::list(cwd, directory, true, prefix, 0, "name-asc").map_err(anyhow::Error::msg)?;
    let mut candidates = Vec::new();
    let mut common = None::<String>;
    let mut truncated = !listing["nextOffset"].is_null();
    for row in listing["entries"].as_array().into_iter().flatten() {
        let Some(name) = row["name"].as_str() else {
            continue;
        };
        if !name.starts_with(prefix) || row["kind"] == "blocked" {
            continue;
        }
        if candidates.len() == MAX_CANDIDATES {
            truncated = true;
            break;
        }
        let folder = row["kind"] == "directory";
        let suffix = if folder { "/" } else { "" };
        candidates.push(
            json!({"label":format!("{name}{suffix}"), "isDirectory":folder,
            "insertText":quote_path(&format!("{head}{name}{suffix}"))}),
        );
        common = Some(match common {
            None => name.to_owned(),
            Some(mut common) => {
                while !name.starts_with(&common) {
                    common.pop();
                }
                common
            }
        });
    }
    let common = common
        .filter(|name| !truncated && candidates.len() > 1 && name.len() > prefix.len())
        .map(|name| quote_path(&format!("{head}{name}")));
    Ok(
        json!({"cwd":listing["project"], "replaceStart":text[..start].encode_utf16().count(),
        "replaceEnd":text[..end].encode_utf16().count(), "candidates":candidates,
        "truncated":truncated, "commonPrefixInsertText":common}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_utf8_and_old_cursors_do_not_corrupt_output() {
        let mut buffer = Output::default();
        let word = "中文🙂".as_bytes();
        buffer.append(&word[..4]);
        assert_eq!(buffer.read(0)["output"], "中");
        buffer.append(&word[4..]);
        assert_eq!(buffer.read(1)["output"], "文🙂");
        assert_eq!(buffer.cursor(), 3);
        buffer.append(&vec![b'a'; MAX_OUTPUT]);
        assert_eq!(buffer.read(0)["reset"], true);
        assert_eq!(buffer.read(buffer.cursor())["output"], "");
    }

    #[test]
    fn duplicate_inputs_are_bound_to_the_exact_bytes_even_after_partial_failure() -> Result<()> {
        let mut receipts = InputReceipts::default();
        receipts.write(1, "x", |_| Ok(()))?;
        receipts.write(1, "x", |_| panic!("replayed"))?;
        assert!(receipts.write(1, "y", |_| panic!("changed input")).is_err());
        assert!(receipts.write(2, "z", |_| bail!("partial")).is_err());
        assert!(
            receipts
                .write(2, "z", |_| panic!("unknown outcome"))
                .is_err()
        );
        Ok(())
    }

    #[test]
    fn completion_handles_utf16_cursors_and_rejects_escapes() -> Result<()> {
        let root = tempfile::tempdir()?;
        std::fs::write(root.path().join("my file"), b"")?;
        let result = complete_path(root.path(), "🙂 mytail", 5)?;
        assert_eq!(result["replaceStart"], 3);
        assert_eq!(result["replaceEnd"], 9);
        assert_eq!(result["candidates"][0]["insertText"], "'my file'");
        assert!(complete_path(root.path(), "🙂", 1).is_err());
        assert!(complete_path(root.path(), "../", 3).is_err());
        assert!(complete_path(root.path(), "x; other", 1).is_err());
        Ok(())
    }
}
pub mod command;
