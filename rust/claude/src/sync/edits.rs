use bridge_domain::recorded_edit::{EditEvidence, RecordedContext, RecordedEdit, valid_path};
use serde_json::Value;
use std::fmt::Write;

fn intact(record: &Value) -> bool {
    record.is_object()
        && record["error"].is_null()
        && record.get("success").is_none_or(|v| v == true)
        && ["truncated", "isError", "is_error", "cut_for_size"]
            .iter()
            .all(|field| record.get(field).is_none_or(|v| v == false))
}

pub(super) fn edit_evidence(event: &Value, block: &Value, user: bool) -> Option<EditEvidence> {
    let message = &event["message"];
    if !crate::timing::primary(event) || !intact(event) || !intact(message) || !intact(block) {
        return None;
    }
    if !user
        && block["type"] == "tool_use"
        && matches!(block["name"].as_str(), Some("Edit" | "Write" | "MultiEdit"))
    {
        let path = block["input"]["file_path"]
            .as_str()
            .filter(|path| valid_path(path))?;
        return Some(EditEvidence::Call {
            id: super::label(&block["id"])?.into(),
            path: Some(path.into()),
        });
    }
    if !user
        || block["type"] != "tool_result"
        || message["content"]
            .as_array()?
            .iter()
            .filter(|v| v["type"] == "tool_result")
            .count()
            != 1
    {
        return None;
    }
    let result = &event["toolUseResult"];
    if !intact(result) {
        return None;
    }
    let path = result["filePath"].as_str()?;
    let original = result["originalFile"].as_str();
    let edit = if result["structuredPatch"]
        .as_array()
        .is_some_and(|items| !items.is_empty())
    {
        structured(path, &result["structuredPatch"], original)?
    } else if result["structuredPatch"].is_null()
        || result["structuredPatch"]
            .as_array()
            .is_some_and(Vec::is_empty)
    {
        let before = if result["type"] == "create" {
            ""
        } else {
            original?
        };
        RecordedEdit::replacement(path, before, result["content"].as_str()?, true)?
    } else {
        return None;
    };
    Some(EditEvidence::Result {
        id: super::label(&block["tool_use_id"])?.into(),
        edits: vec![edit],
    })
}

fn structured(path: &str, hunks: &Value, original: Option<&str>) -> Option<RecordedEdit> {
    if !valid_path(path) {
        return None;
    }
    let hunks = hunks.as_array()?;
    if hunks.is_empty() || hunks.len() > 2047 {
        return None;
    }
    let mut patch = String::new();
    let (mut added, mut removed) = (0, 0);
    for hunk in hunks {
        if !intact(hunk) {
            return None;
        }
        let old = hunk["oldStart"].as_u64()?;
        let new = hunk["newStart"].as_u64()?;
        let mut left = hunk["oldLines"].as_u64()?;
        let mut right = hunk["newLines"].as_u64()?;
        if old == 0 && left != 0 || new == 0 && right != 0 || old.max(new) > u64::from(u32::MAX) {
            return None;
        }
        writeln!(patch, "@@ -{old},{left} +{new},{right} @@").ok()?;
        for line in hunk["lines"].as_array()? {
            let line = line.as_str()?;
            if line.contains(['\n', '\0']) {
                return None;
            }
            match line.as_bytes().first()? {
                b'+' => {
                    right = right.checked_sub(1)?;
                    added += 1;
                }
                b'-' => {
                    left = left.checked_sub(1)?;
                    removed += 1;
                }
                b' ' => {
                    left = left.checked_sub(1)?;
                    right = right.checked_sub(1)?;
                }
                _ if line == r"\ No newline at end of file" => (),
                _ => return None,
            }
            writeln!(patch, "{line}").ok()?;
            if patch.len() > bridge_domain::HistoryFileRequest::MAX_BYTES {
                return None;
            }
        }
        if left != 0 || right != 0 {
            return None;
        }
    }
    if added + removed == 0 {
        return None;
    }
    let context = original.and_then(|text| snapshot_context(hunks, text));
    Some(RecordedEdit {
        path: path.to_owned(),
        added,
        removed,
        patch,
        context,
    })
}

// A saved pre-image supplies omitted lines only if all old lines and both
// sets of coordinates agree. Never resolve the recorded path on disk.
fn snapshot_context(hunks: &[Value], original: &str) -> Option<RecordedContext> {
    if original.len() > bridge_domain::HistoryFileRequest::MAX_BYTES || original.contains('\0') {
        return None;
    }
    let lines: Vec<_> = original.lines().take(50_001).collect();
    if lines.len() > 50_000 {
        return None;
    }
    let (mut old, mut new) = (0usize, 0usize);
    let mut gaps = Vec::new();
    let mut omitted = Vec::new();
    for hunk in hunks {
        let start = |key: &str, count: &str| {
            let n = usize::try_from(hunk[key].as_u64()?).ok()?;
            n.checked_sub(usize::from(hunk[count].as_u64()? > 0))
        };
        let from = start("oldStart", "oldLines")?;
        let gap = from.checked_sub(old)?;
        if start("newStart", "newLines")? != new + gap {
            return None;
        }
        gaps.push(gap);
        omitted.extend(lines.get(old..from)?.iter().map(|s| (*s).to_owned()));
        old = from;
        new += gap;
        for line in hunk["lines"].as_array()? {
            let line = line.as_str()?;
            if line.starts_with('\\') {
                continue;
            }
            if !line.starts_with('+') {
                if *lines.get(old)? != line[1..].trim_end_matches('\r') {
                    return None;
                }
                old += 1;
            }
            if !line.starts_with('-') {
                new += 1;
            }
        }
    }
    gaps.push(lines.len() - old);
    omitted.extend(lines[old..].iter().map(|s| (*s).to_owned()));
    Some(RecordedContext { gaps, omitted })
}
