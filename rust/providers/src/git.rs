use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    process::{Command, ExitStatus, Output, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

const MAX_STATUS_OUTPUT: usize = 4 * 1024 * 1024;
const MAX_DIFF_OUTPUT: usize = 2 * 1024 * 1024;
const MAX_HISTORY_OUTPUT: usize = 2 * 1024 * 1024;
const MAX_COMMIT_MESSAGE: usize = 512 * 1024;
const MAX_HISTORY_BLOB: usize = 512 * 1024;
const MAX_GIT_STDERR: usize = 64 * 1024;
const MAX_PATH_LENGTH: usize = 4096;
const MAX_DIFF_LINES: usize = 8000;
const GIT_READ_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Clone, Debug, Default)]
pub struct StatusOptions {
    pub section: String,
    pub offset: usize,
    pub limit: Option<usize>,
    pub collapse_untracked: bool,
    pub untracked_path: String,
}

pub fn status(root: &Path, options: StatusOptions) -> Result<Value, String> {
    if !matches!(
        options.section.as_str(),
        "all" | "staged" | "unstaged" | "untracked" | "conflict"
    ) {
        return Err("Git 列表筛选无效".into());
    }
    if options.offset > usize::MAX.saturating_sub(options.limit.unwrap_or(0))
        || options
            .limit
            .is_some_and(|limit| !(1..=200).contains(&limit))
    {
        return Err("Git 列表分页参数无效".into());
    }
    let context = repository_context(root)?;
    let output = run_git(
        root,
        [
            "status",
            "--porcelain=v2",
            "-z",
            "--branch",
            "--untracked-files=all",
            "--",
            ".",
        ],
    )?;
    if output.stdout.len() > MAX_STATUS_OUTPUT {
        return Err("Git 状态输出过大，请在电脑上查看".into());
    }
    if !output.status.success() {
        return Err("当前项目 Git 状态不可读取".into());
    }
    let parsed = parse_status(&output.stdout, &context.scope)?;
    let version = hex::encode(Sha256::digest(&output.stdout));
    let all_counts = counts(&parsed.entries);
    let mut entries = parsed.entries;
    if !options.untracked_path.is_empty() {
        let prefix = normalize_relative(options.untracked_path.trim_end_matches('/'))?;
        let prefix = format!("{prefix}/");
        entries.retain(|entry| {
            entry["untracked"] == true
                && entry["path"]
                    .as_str()
                    .is_some_and(|path| path.starts_with(&prefix))
        });
    } else {
        match options.section.as_str() {
            "staged" => entries.retain(|entry| {
                entry["conflict"] != true && entry["untracked"] != true && entry["index"] != "."
            }),
            "unstaged" => entries.retain(|entry| {
                entry["conflict"] != true && entry["untracked"] != true && entry["worktree"] != "."
            }),
            "untracked" => entries.retain(|entry| entry["untracked"] == true),
            "conflict" => entries.retain(|entry| entry["conflict"] == true),
            _ => {}
        }
    }
    let view_counts = counts(&entries);
    if options.collapse_untracked && options.untracked_path.is_empty() && entries.len() > 200 {
        entries = collapse_untracked(entries);
    }
    let total = entries.len();
    let offset = if let Some(limit) = options.limit {
        if offset_out_of_range(options.offset, total) {
            total.saturating_sub(1) / limit * limit
        } else {
            options.offset
        }
    } else {
        0
    };
    let page = if let Some(limit) = options.limit {
        entries
            .iter()
            .skip(offset)
            .take(limit)
            .cloned()
            .collect::<Vec<_>>()
    } else {
        entries.clone()
    };
    let operation = if context.git_dir.join("MERGE_HEAD").is_file() {
        Some("merge")
    } else if [
        "rebase-merge",
        "rebase-apply",
        "CHERRY_PICK_HEAD",
        "REVERT_HEAD",
    ]
    .iter()
    .any(|name| context.git_dir.join(name).exists())
    {
        Some("other")
    } else {
        None
    };
    Ok(json!({
        "available": true,
        "readOnly": true,
        "project": root.file_name().and_then(|name| name.to_str()).unwrap_or(&context.repository),
        "repository": context.repository,
        "scope": context.scope,
        "branch": parsed.branch,
        "version": version,
        "operation": operation,
        "commit": parsed.commit,
        "upstream": parsed.upstream,
        "ahead": parsed.ahead,
        "behind": parsed.behind,
        "entries": page,
        "counts": all_counts,
        "viewCounts": view_counts,
        "total": total,
        "offset": offset,
        "nextOffset": (offset + page.len() < total).then_some(offset + page.len()),
        "untrackedPath": options.untracked_path,
        "section": options.section,
    }))
}

pub fn diff(root: &Path, path: &str, section: &str) -> Result<Value, String> {
    if !matches!(section, "staged" | "unstaged" | "untracked" | "conflict") {
        return Err("Git 差异类型无效".into());
    }
    let relative = normalize_relative(path)?;
    let state = status(
        root,
        StatusOptions {
            section: "all".into(),
            limit: None,
            ..StatusOptions::default()
        },
    )?;
    let Some(entry) = state["entries"]
        .as_array()
        .and_then(|entries| entries.iter().find(|entry| entry["path"] == relative))
    else {
        return Err("文件状态已变化，请刷新 Git 状态".into());
    };
    let valid_section = if entry["conflict"] == true {
        "conflict"
    } else if entry["untracked"] == true {
        "untracked"
    } else {
        "tracked"
    };
    if valid_section == "conflict" && section != "conflict"
        || valid_section == "untracked" && section != "untracked"
        || valid_section == "tracked"
            && (!matches!(section, "staged" | "unstaged")
                || entry[if section == "staged" {
                    "index"
                } else {
                    "worktree"
                }] == ".")
    {
        return Err("文件状态已变化，请刷新 Git 状态".into());
    }
    let base = json!({"path":relative,"section":section,"oldPath":entry["oldPath"],"kind":"diff"});
    if matches!(section, "conflict" | "untracked") {
        let Some(bytes) = crate::workspace::bounded_file_bytes(root, &relative, MAX_DIFF_OUTPUT)?
        else {
            return Ok(with_kind(base, "large"));
        };
        return if section == "untracked" {
            untracked_diff(base, &relative, &bytes)
        } else {
            text_or_binary(base, &bytes, true)
        };
    }
    // Cached diffs use HEAD and index objects, independently of the working tree.
    let change = if section == "staged" {
        &entry["index"]
    } else {
        &entry["worktree"]
    };
    if section == "unstaged" && change != "D" {
        resolve_regular_file(root, &relative)?;
    }
    let args = if section == "staged" {
        vec![
            "diff",
            "--cached",
            "--no-ext-diff",
            "--no-textconv",
            "--no-color",
            "--unified=3",
            "--",
            relative.as_str(),
        ]
    } else {
        vec![
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "--no-color",
            "--unified=3",
            "--",
            relative.as_str(),
        ]
    };
    let output = run_git(root, args)?;
    if !output.status.success() {
        return Err("文件差异不可读取".into());
    }
    if output.stdout.len() > MAX_DIFF_OUTPUT {
        return Ok(with_kind(base, "large"));
    }
    text_or_binary(base, &output.stdout, false)
}

pub fn history(root: &Path, limit: usize, reference: &str) -> Result<Value, String> {
    if !(1..=1000).contains(&limit) || !matches!(reference, "all" | "current") {
        return Err("历史查询无效".into());
    }
    let context = repository_context(root)?;
    let head = head_commit(root)?;
    if reference == "current" && head.is_none() {
        return Ok(json!({"commits": [], "hasMore": false}));
    }
    let mut args = vec![
        "log".to_owned(),
        "--topo-order".to_owned(),
        "-n".to_owned(),
        (limit + 1).to_string(),
        "--format=%H%x00%P%x00%an%x00%aI%x00%s%x00%D".to_owned(),
        "-z".to_owned(),
    ];
    if reference == "all" {
        args.push("--all".into());
    } else {
        args.push("HEAD".into());
    }
    args.push("--".into());
    let output = run_git_bounded(root, args, MAX_HISTORY_OUTPUT, MAX_GIT_STDERR)?;
    if !output.status.success() || output.stdout_truncated || output.stderr_truncated {
        return Err("历史记录不可读取或过大，请在电脑上检查仓库".into());
    }
    let mut fields = String::from_utf8_lossy(&output.stdout)
        .split('\0')
        .map(str::to_owned)
        .collect::<Vec<_>>();
    if fields.last().is_some_and(String::is_empty) {
        fields.pop();
    }
    if fields.len() % 6 != 0 {
        return Err("历史记录不可读取或过大，请在电脑上检查仓库".into());
    }
    let mut commits = Vec::with_capacity(fields.len() / 6);
    for record in fields.chunks(6) {
        let parents = record[1]
            .split_whitespace()
            .map(str::to_owned)
            .collect::<Vec<_>>();
        commits.push(json!({
            "id": record[0],
            "parents": parents,
            "author": record[2],
            "date": record[3],
            "subject": record[4],
            "refs": record[5],
        }));
    }
    let has_more = commits.len() > limit;
    commits.truncate(limit);
    Ok(json!({
        "commits": commits,
        "hasMore": has_more,
        "scope": context.scope,
    }))
}

pub fn commit_detail(root: &Path, revision: &str) -> Result<Value, String> {
    validate_revision(revision)?;
    let context = repository_context(root)?;
    let resolved = resolve_commit(root, revision)?;
    let show = run_git_bounded(
        root,
        [
            "show",
            "-s",
            "--format=%H%x00%P%x00%an%x00%aI%x00%B",
            resolved.as_str(),
            "--",
        ],
        MAX_COMMIT_MESSAGE,
        MAX_GIT_STDERR,
    )?;
    if !show.status.success() || show.stdout_truncated || show.stderr_truncated {
        return Err("提交详情不可读取".into());
    }
    let show_text = String::from_utf8_lossy(&show.stdout);
    let mut fields = show_text.splitn(5, '\0');
    let id = fields.next().unwrap_or_default();
    let parents = fields
        .next()
        .unwrap_or_default()
        .split_whitespace()
        .map(str::to_owned)
        .collect::<Vec<_>>();
    let author = fields.next().unwrap_or_default();
    let date = fields.next().unwrap_or_default();
    let message = fields.next().ok_or_else(|| "提交详情不可读取".to_owned())?;
    if id != revision {
        return Err("提交详情不可读取".into());
    }

    let mut args = vec![
        "diff-tree",
        "--no-commit-id",
        "--raw",
        "--no-abbrev",
        "-z",
        "-r",
        "-M",
        "--no-ext-diff",
        "--no-textconv",
        "--no-textconv",
    ];
    if parents.is_empty() {
        args.push("--root");
        args.push(id);
    } else {
        args.push(&parents[0]);
        args.push(id);
    }
    args.extend(["--", "."]);
    let files = run_git_bounded(root, args, MAX_STATUS_OUTPUT, MAX_GIT_STDERR)?;
    if !files.status.success() || files.stdout_truncated || files.stderr_truncated {
        return Err("此提交的文件列表过大或不可读取".into());
    }
    let entries = parse_historical_entries(&files.stdout, &context.scope)?;
    Ok(json!({
        "id": id,
        "parents": parents,
        "author": author,
        "date": date,
        "message": message.trim_end(),
        "entries": entries,
    }))
}

pub fn historical_diff(root: &Path, revision: &str, path: &str) -> Result<Value, String> {
    let path = normalize_relative(path)?;
    let detail = commit_detail(root, revision)?;
    let Some(entry) = detail["entries"]
        .as_array()
        .and_then(|entries| entries.iter().find(|entry| entry["path"] == path))
    else {
        return Err("文件不属于此提交的项目变更".into());
    };
    let base = json!({
        "path": path,
        "oldPath": entry["oldPath"],
        "kind": "diff",
    });
    if entry["submodule"] == true {
        return Ok(with_kind(base, "submodule"));
    }
    let old_id = entry["oldId"]
        .as_str()
        .ok_or_else(|| "历史文件对象不可读取".to_owned())?;
    let new_id = entry["newId"]
        .as_str()
        .ok_or_else(|| "历史文件对象不可读取".to_owned())?;
    let Some(before) = historical_blob(root, old_id)? else {
        return Ok(with_kind(base, "large"));
    };
    let Some(after) = historical_blob(root, new_id)? else {
        return Ok(with_kind(base, "large"));
    };
    historical_text_diff(base, &before, &after, entry["oldPath"].as_str(), &path)
}

pub fn branches(root: &Path) -> Result<Value, String> {
    let _context = repository_context(root)?;
    let current = current_branch(root)?;
    let output = run_git_bounded(
        root,
        [
            "for-each-ref",
            "--sort=refname",
            "--format=%(refname:short)%00%(objectname)%00%(upstream:short)",
            "refs/heads/",
        ],
        MAX_STATUS_OUTPUT,
        MAX_GIT_STDERR,
    )?;
    if !output.status.success() || output.stdout_truncated || output.stderr_truncated {
        return Err("无法读取分支列表".into());
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let mut entries = Vec::new();
    for line in text.lines().filter(|line| !line.is_empty()) {
        let fields = line.split('\0').collect::<Vec<_>>();
        if fields.len() != 3 {
            return Err("无法读取分支列表".into());
        }
        entries.push(json!({
            "name": fields[0],
            "id": fields[1],
            "upstream": fields[2],
            "current": fields[0] == current,
        }));
    }
    Ok(json!({"branches": entries}))
}

fn head_commit(root: &Path) -> Result<Option<String>, String> {
    let output = run_git_bounded(
        root,
        ["rev-parse", "--verify", "--quiet", "HEAD"],
        256,
        MAX_GIT_STDERR,
    )?;
    if output.stdout_truncated || output.stderr_truncated {
        return Err("无法读取提交历史".into());
    }
    if !output.status.success() {
        return Ok(None);
    }
    let commit = String::from_utf8(output.stdout)
        .map_err(|_| "无法读取提交历史".to_owned())?
        .trim()
        .to_owned();
    if !matches!(commit.len(), 40 | 64)
        || !commit
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        return Err("无法读取提交历史".into());
    }
    Ok(Some(commit))
}

fn current_branch(root: &Path) -> Result<String, String> {
    let output = run_git_bounded(
        root,
        ["symbolic-ref", "--quiet", "--short", "HEAD"],
        4096,
        MAX_GIT_STDERR,
    )?;
    if output.stdout_truncated || output.stderr_truncated {
        return Err("无法读取分支列表".into());
    }
    if !output.status.success() {
        return Ok("(detached)".into());
    }
    let branch = String::from_utf8(output.stdout)
        .map_err(|_| "无法读取分支列表".to_owned())?
        .trim()
        .to_owned();
    if branch.is_empty() {
        return Err("无法读取分支列表".into());
    }
    Ok(branch)
}

fn validate_revision(revision: &str) -> Result<(), String> {
    if !matches!(revision.len(), 40 | 64)
        || !revision
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        return Err("提交标识无效，请刷新历史".into());
    }
    Ok(())
}

fn resolve_commit(root: &Path, revision: &str) -> Result<String, String> {
    let expression = format!("{revision}^{{commit}}");
    let output = run_git_bounded(
        root,
        [
            "rev-parse",
            "--verify",
            "--end-of-options",
            expression.as_str(),
        ],
        256,
        MAX_GIT_STDERR,
    )?;
    if !output.status.success() || output.stdout_truncated || output.stderr_truncated {
        return Err("提交标识无效，请刷新历史".into());
    }
    let resolved = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    if resolved != revision {
        return Err("提交标识无效，请刷新历史".into());
    }
    Ok(resolved)
}

fn parse_historical_entries(bytes: &[u8], scope: &str) -> Result<Vec<Value>, String> {
    let prefix = if scope == "." {
        String::new()
    } else {
        format!("{scope}/")
    };
    let records = bytes.split(|byte| *byte == 0).collect::<Vec<_>>();
    let mut entries = Vec::new();
    let mut index = 0;
    while index < records.len() {
        if records[index].is_empty() {
            index += 1;
            continue;
        }
        let header = String::from_utf8_lossy(records[index]);
        let fields = header
            .strip_prefix(':')
            .ok_or_else(|| "此提交的文件列表过大或不可读取".to_owned())?
            .split_whitespace()
            .collect::<Vec<_>>();
        if fields.len() != 5 || index + 1 >= records.len() {
            return Err("此提交的文件列表过大或不可读取".into());
        }
        let old_mode = fields[0];
        let mode = fields[1];
        let mut old_id = fields[2].to_owned();
        let new_id = fields[3];
        let change = fields[4];
        let raw_path = String::from_utf8_lossy(records[index + 1]).into_owned();
        index += 2;
        let old_raw_path = if change.starts_with('R') || change.starts_with('C') {
            if index >= records.len() {
                return Err("此提交的文件列表过大或不可读取".into());
            }
            let old_path = raw_path.clone();
            let path = String::from_utf8_lossy(records[index]).into_owned();
            index += 1;
            Some((old_path, path))
        } else {
            None
        };
        let has_old_path = old_raw_path.is_some();
        let (raw_old_path, raw_path) = match old_raw_path {
            Some((old_path, path)) => (Some(old_path), path),
            None => (None, raw_path),
        };
        if !raw_path.starts_with(&prefix) {
            continue;
        }
        let path = raw_path[prefix.len()..].to_owned();
        normalize_relative(&path).map_err(|_| "此提交的文件列表过大或不可读取".to_owned())?;
        let old_path = raw_old_path
            .filter(|old_path| old_path.starts_with(&prefix))
            .map(|old_path| {
                let relative = old_path[prefix.len()..].to_owned();
                normalize_relative(&relative)
                    .map(|_| relative)
                    .map_err(|_| "此提交的文件列表过大或不可读取".to_owned())
            })
            .transpose()?;
        if old_path.is_none() && has_old_path {
            old_id = "0".repeat(old_id.len());
        }
        entries.push(json!({
            "path": path,
            "oldPath": old_path,
            "change": change.chars().next().unwrap_or_default().to_string(),
            "oldId": old_id,
            "newId": new_id,
            "submodule": old_mode == "160000" || mode == "160000",
        }));
    }
    Ok(entries)
}

fn historical_blob(root: &Path, object_id: &str) -> Result<Option<Vec<u8>>, String> {
    if object_id.is_empty() || object_id.bytes().all(|byte| byte == b'0') {
        return Ok(Some(Vec::new()));
    }
    if !matches!(object_id.len(), 40 | 64)
        || !object_id
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        return Err("历史文件对象不可读取".into());
    }
    let output = run_git_bounded(
        root,
        ["cat-file", "blob", object_id],
        MAX_HISTORY_BLOB,
        MAX_GIT_STDERR,
    )?;
    if output.stdout_truncated {
        return Ok(None);
    }
    if !output.status.success() || output.stderr_truncated {
        return Err("历史文件对象不可读取".into());
    }
    Ok(Some(output.stdout))
}

fn historical_text_diff(
    base: Value,
    before: &[u8],
    after: &[u8],
    old_path: Option<&str>,
    path: &str,
) -> Result<Value, String> {
    if before.len() > MAX_HISTORY_BLOB || after.len() > MAX_HISTORY_BLOB {
        return Ok(with_kind(base, "large"));
    }
    if before.contains(&0) || after.contains(&0) {
        return Ok(with_kind(base, "binary"));
    }
    let (Ok(before_text), Ok(after_text)) =
        (std::str::from_utf8(before), std::str::from_utf8(after))
    else {
        return Ok(with_kind(base, "binary"));
    };
    if python_line_count(before_text) + python_line_count(after_text) > MAX_DIFF_LINES {
        return Ok(with_kind(base, "large"));
    }
    let temp = tempfile::tempdir().map_err(|_| "无法准备历史差异".to_owned())?;
    let before_path = temp.path().join("before");
    let after_path = temp.path().join("after");
    fs::write(&before_path, before).map_err(|_| "无法准备历史差异".to_owned())?;
    fs::write(&after_path, after).map_err(|_| "无法准备历史差异".to_owned())?;
    let output = run_git_bounded(
        temp.path(),
        [
            "diff".into(),
            "--no-index".into(),
            "--no-ext-diff".into(),
            "--no-textconv".into(),
            "--no-textconv".into(),
            "--no-color".into(),
            "--no-prefix".into(),
            "--unified=3".into(),
            "--".into(),
            before_path.as_os_str().to_owned(),
            after_path.as_os_str().to_owned(),
        ],
        MAX_DIFF_OUTPUT,
        MAX_GIT_STDERR,
    )?;
    if output.stdout_truncated {
        return Ok(with_kind(base, "large"));
    }
    if output.stderr_truncated || !matches!(output.status.code(), Some(0 | 1)) {
        return Err("历史差异不可读取".into());
    }
    let raw_diff = String::from_utf8(output.stdout).map_err(|_| "历史差异编码无效".to_owned())?;
    let text = normalize_unified_diff(&raw_diff, old_path.unwrap_or(path), path)?;
    let mut result = base;
    result["text"] = json!(text);
    result["metadataOnly"] = json!(text.is_empty());
    Ok(result)
}

fn python_line_count(text: &str) -> usize {
    let mut count = 0;
    let mut line_start = 0;
    let mut chars = text.char_indices().peekable();
    while let Some((index, character)) = chars.next() {
        if matches!(
            character,
            '\n' | '\r' | '\u{000b}' | '\u{000c}' | '\u{001c}'
                ..='\u{001e}' | '\u{0085}' | '\u{2028}' | '\u{2029}'
        ) {
            count += 1;
            if character == '\r' && chars.peek().is_some_and(|(_, next)| *next == '\n') {
                chars.next();
            }
            line_start = chars.peek().map(|(next, _)| *next).unwrap_or(text.len());
            if index == text.len() {
                break;
            }
        }
    }
    if line_start < text.len() {
        count += 1;
    }
    count
}

fn normalize_unified_diff(raw: &str, old_path: &str, path: &str) -> Result<String, String> {
    let lines = raw.split_inclusive('\n').collect::<Vec<_>>();
    let Some(index) = lines
        .windows(2)
        .position(|pair| pair[0].starts_with("--- ") && pair[1].starts_with("+++ "))
    else {
        if raw.is_empty() {
            return Ok(String::new());
        }
        return Err("历史差异不可读取".into());
    };
    let mut output = format!("--- {old_path}\n+++ {path}\n");
    for line in &lines[index + 2..] {
        output.push_str(line);
    }
    Ok(output)
}

fn untracked_diff(base: Value, path: &str, bytes: &[u8]) -> Result<Value, String> {
    if bytes.len() > MAX_DIFF_OUTPUT {
        return Ok(with_kind(base, "large"));
    }
    if bytes.contains(&0) {
        return Ok(with_kind(base, "binary"));
    }
    let text = match std::str::from_utf8(bytes) {
        Ok(text) => text,
        Err(_) => return Ok(with_kind(base, "binary")),
    };
    let lines = text.lines().collect::<Vec<_>>();
    if lines.len() > MAX_DIFF_LINES {
        return Ok(with_kind(base, "large"));
    }
    let mut diff = format!(
        "--- /dev/null\n+++ b/{path}\n@@ -0,0 +1,{} @@\n",
        lines.len()
    );
    for line in lines {
        diff.push('+');
        diff.push_str(line);
        diff.push('\n');
    }
    let mut result = base;
    result["text"] = json!(diff);
    result["metadataOnly"] = json!(false);
    Ok(result)
}

fn text_or_binary(mut base: Value, bytes: &[u8], conflict: bool) -> Result<Value, String> {
    if bytes.len() > MAX_DIFF_OUTPUT {
        return Ok(with_kind(base, "large"));
    }
    if bytes.contains(&0) || std::str::from_utf8(bytes).is_err() {
        return Ok(with_kind(base, "binary"));
    }
    let text = String::from_utf8(bytes.to_vec()).map_err(|_| "差异内容不是 UTF-8".to_owned())?;
    if text.lines().count() > MAX_DIFF_LINES {
        return Ok(with_kind(base, "large"));
    }
    base["kind"] = json!(if conflict { "conflict" } else { "diff" });
    base["text"] = json!(text);
    base["metadataOnly"] = json!(text.is_empty());
    Ok(base)
}

fn with_kind(mut value: Value, kind: &str) -> Value {
    value["kind"] = json!(kind);
    value
}

#[derive(Clone, Debug)]
struct RepositoryContext {
    repository: String,
    scope: String,
    git_dir: PathBuf,
}

#[derive(Clone, Debug)]
struct StatusEntry {
    path: String,
    old_path: Option<String>,
    index: char,
    worktree: char,
    conflict: bool,
    untracked: bool,
    submodule: bool,
}

impl StatusEntry {
    fn value(&self) -> Value {
        json!({"path":self.path,"oldPath":self.old_path,"index":self.index.to_string(),
            "worktree":self.worktree.to_string(),"conflict":self.conflict,"untracked":self.untracked,
            "submodule":self.submodule})
    }
}

#[derive(Default)]
struct ParsedStatus {
    entries: Vec<Value>,
    branch: String,
    commit: String,
    upstream: Option<String>,
    ahead: Option<i64>,
    behind: Option<i64>,
}

fn repository_context(root: &Path) -> Result<RepositoryContext, String> {
    let top = git_text(root, ["rev-parse", "--show-toplevel"])?;
    let top = PathBuf::from(top.trim())
        .canonicalize()
        .map_err(|_| "当前项目不是 Git 工作区，或仓库不可访问".to_owned())?;
    let root = root
        .canonicalize()
        .map_err(|_| "Codex 项目目录不可用或已变化".to_owned())?;
    let scope = root
        .strip_prefix(&top)
        .map_err(|_| "项目目录不在 Git 仓库内".to_owned())?
        .to_string_lossy()
        .replace('\\', "/");
    let repository = top
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty())
        .ok_or_else(|| "Git 仓库名称无效".to_owned())?
        .to_owned();
    let git_dir =
        PathBuf::from(git_text(root.as_path(), ["rev-parse", "--absolute-git-dir"])?.trim());
    Ok(RepositoryContext {
        repository,
        scope: if scope.is_empty() { ".".into() } else { scope },
        git_dir,
    })
}

fn parse_status(bytes: &[u8], scope: &str) -> Result<ParsedStatus, String> {
    let prefix = if scope == "." {
        String::new()
    } else {
        format!("{scope}/")
    };
    let records = bytes
        .split(|byte| *byte == 0)
        .filter(|record| !record.is_empty())
        .collect::<Vec<_>>();
    let mut result = ParsedStatus::default();
    let mut index = 0;
    while index < records.len() {
        let record =
            std::str::from_utf8(records[index]).map_err(|_| "Git 状态编码无效".to_owned())?;
        if let Some(header) = record.strip_prefix("# ") {
            let mut fields = header.splitn(2, ' ');
            match (fields.next(), fields.next()) {
                (Some("branch.head"), Some(value)) => result.branch = value.into(),
                (Some("branch.oid"), Some(value)) => result.commit = value.into(),
                (Some("branch.upstream"), Some(value)) => result.upstream = Some(value.into()),
                (Some("branch.ab"), Some(value)) => {
                    let parts = value.split_whitespace().collect::<Vec<_>>();
                    result.ahead = parts
                        .first()
                        .and_then(|value| value.strip_prefix('+'))
                        .and_then(|value| value.parse().ok());
                    result.behind = parts
                        .get(1)
                        .and_then(|value| value.strip_prefix('-'))
                        .and_then(|value| value.parse().ok());
                }
                _ => {}
            }
            index += 1;
            continue;
        }
        // Porcelain v2 -z reports repository-relative paths, including literal spaces.
        // Only the fixed prefix is space-delimited. A rename consumes a second NUL record.
        let kind = record.split(' ').next().unwrap_or_default();
        let fields = match kind {
            "?" => 2,
            "1" => 9,
            "2" => 10,
            "u" => 11,
            _ => {
                index += 1;
                continue;
            }
        };
        let parts = record.splitn(fields, ' ').collect::<Vec<_>>();
        if parts.len() != fields {
            return Err("Git 状态记录无效".into());
        }
        let old_path = if kind == "2" {
            index += 1;
            let old = records.get(index).ok_or("Git 重命名记录不完整")?;
            std::str::from_utf8(old)
                .map_err(|_| "Git 状态编码无效")?
                .strip_prefix(&prefix)
                .map(normalize_relative)
                .transpose()?
        } else {
            None
        };
        let Some(path) = parts[fields - 1].strip_prefix(&prefix) else {
            index += 1;
            continue;
        };
        let xy = if kind == "?" { "??" } else { parts[1] };
        let entry = StatusEntry {
            path: normalize_relative(path)?,
            old_path,
            index: xy.chars().next().unwrap_or('.'),
            worktree: xy.chars().nth(1).unwrap_or('.'),
            conflict: kind == "u",
            untracked: kind == "?",
            submodule: kind != "?" && parts[2].starts_with('S'),
        };
        result.entries.push(entry.value());
        index += 1;
    }
    if result.branch.is_empty() {
        result.branch = "(detached)".into();
    }
    if result.commit.is_empty() {
        result.commit = "(initial)".into();
    }
    Ok(result)
}

fn counts(entries: &[Value]) -> Value {
    let mut result = [0u64; 5];
    for entry in entries {
        result[0] += 1;
        if entry["conflict"] == true {
            result[4] += 1;
        } else if entry["untracked"] == true {
            result[3] += 1;
        } else {
            if entry["index"] != "." {
                result[1] += 1;
            }
            if entry["worktree"] != "." {
                result[2] += 1;
            }
        }
    }
    json!({"total":result[0],"staged":result[1],"unstaged":result[2],"untracked":result[3],"conflict":result[4]})
}

fn collapse_untracked(entries: Vec<Value>) -> Vec<Value> {
    let mut output = Vec::new();
    let mut groups = std::collections::BTreeMap::<String, Value>::new();
    for entry in entries {
        let path = entry["path"].as_str().unwrap_or_default();
        if entry["untracked"] == true && path.contains('/') {
            let directory = format!("{}/", path.split('/').next().unwrap_or_default());
            let group = groups.entry(directory.clone()).or_insert_with(|| {
                let mut value = entry.clone();
                value["path"] = json!(directory);
                value["directory"] = json!(true);
                value["count"] = json!(0);
                value
            });
            group["count"] = json!(group["count"].as_u64().unwrap_or_default() + 1);
        } else {
            output.push(entry);
        }
    }
    output.extend(groups.into_values());
    output.sort_by(|a, b| {
        a["path"]
            .as_str()
            .unwrap_or_default()
            .cmp(b["path"].as_str().unwrap_or_default())
    });
    output
}

fn offset_out_of_range(offset: usize, total: usize) -> bool {
    total == 0 || offset >= total
}

fn normalize_relative(path: &str) -> Result<String, String> {
    if path.is_empty()
        || path.len() > MAX_PATH_LENGTH
        || path.contains('\\')
        || path.starts_with('/')
        || path.contains(':')
        || path.chars().any(char::is_control)
    {
        return Err("Git 文件路径无效".into());
    }
    let parts = path.split('/').collect::<Vec<_>>();
    if parts.iter().any(|part| {
        part.is_empty() || *part == "." || *part == ".." || part.eq_ignore_ascii_case(".git")
    }) {
        return Err("Git 文件路径无效".into());
    }
    Ok(parts.join("/"))
}

fn resolve_regular_file(root: &Path, path: &str) -> Result<PathBuf, String> {
    let root = root
        .canonicalize()
        .map_err(|_| "Codex 项目目录不可用或已变化".to_owned())?;
    let target = root.join(path);
    let metadata = fs::symlink_metadata(&target).map_err(|_| "文件不存在或不可用".to_owned())?;
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return Err("仅支持普通文件差异".into());
    }
    let canonical = target
        .canonicalize()
        .map_err(|_| "文件不存在或不可用".to_owned())?;
    if !canonical.starts_with(root) {
        return Err("文件不在当前项目内".into());
    }
    Ok(canonical)
}

fn git_text(root: &Path, args: impl IntoIterator<Item = &'static str>) -> Result<String, String> {
    let output = run_git(root, args)?;
    if !output.status.success() {
        return Err("当前项目不是 Git 工作区，或仓库不可访问".into());
    }
    String::from_utf8(output.stdout).map_err(|_| "Git 输出编码无效".into())
}

fn run_git(
    root: &Path,
    args: impl IntoIterator<Item = impl AsRef<std::ffi::OsStr>>,
) -> Result<Output, String> {
    let output = run_git_bounded(root, args, MAX_STATUS_OUTPUT, MAX_GIT_STDERR)?;
    if output.stderr_truncated {
        return Err("Git 错误输出过大".into());
    }
    Ok(Output {
        status: output.status,
        stdout: output.stdout,
        stderr: output.stderr,
    })
}

struct BoundedOutput {
    status: ExitStatus,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    stdout_truncated: bool,
    stderr_truncated: bool,
}

fn run_git_bounded(
    root: &Path,
    args: impl IntoIterator<Item = impl AsRef<std::ffi::OsStr>>,
    max_stdout: usize,
    max_stderr: usize,
) -> Result<BoundedOutput, String> {
    let mut config = git_command(root);
    config.args([
        "config",
        "--null",
        "--name-only",
        "--get-regexp",
        r"^filter\..*\.(clean|process|required)$",
    ]);
    let filters = run_command_bounded(config, MAX_GIT_STDERR, MAX_GIT_STDERR)?;
    if !matches!(filters.status.code(), Some(0 | 1))
        || filters.stdout_truncated
        || filters.stderr_truncated
    {
        return Err("Git 过滤器配置不可安全读取".into());
    }
    let mut command = git_command(root);
    for name in filters
        .stdout
        .split(|byte| *byte == 0)
        .filter(|name| !name.is_empty())
    {
        let name = std::str::from_utf8(name).map_err(|_| "Git 过滤器配置编码无效".to_owned())?;
        if name.contains(['=', '\0', '\n', '\r']) {
            return Err("Git 过滤器配置无效".into());
        }
        let value = if name.ends_with(".required") {
            "false"
        } else {
            ""
        };
        command.args(["-c", &format!("{name}={value}")]);
    }
    command.args(args);
    run_command_bounded(command, max_stdout, max_stderr)
}

fn run_command_bounded(
    mut command: Command,
    max_stdout: usize,
    max_stderr: usize,
) -> Result<BoundedOutput, String> {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn().map_err(|_| "无法启动 Git".to_owned())?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| "无法读取 Git 输出".to_owned())?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| "无法读取 Git 错误输出".to_owned())?;
    let stdout_overflow = Arc::new(AtomicBool::new(false));
    let stderr_overflow = Arc::new(AtomicBool::new(false));
    let stdout_flag = Arc::clone(&stdout_overflow);
    let stderr_flag = Arc::clone(&stderr_overflow);
    let stdout_reader = thread::spawn(move || read_bounded(stdout, max_stdout, stdout_flag));
    let stderr_reader = thread::spawn(move || read_bounded(stderr, max_stderr, stderr_flag));
    let started = Instant::now();
    let mut timed_out = false;
    let status = loop {
        if stdout_overflow.load(Ordering::Acquire) || stderr_overflow.load(Ordering::Acquire) {
            let _ = child.kill();
            break child.wait().map_err(|_| "Git 操作失败".to_owned())?;
        }
        if started.elapsed() >= GIT_READ_TIMEOUT {
            timed_out = true;
            let _ = child.kill();
            break child.wait().map_err(|_| "Git 操作失败".to_owned())?;
        }
        if let Some(status) = child.try_wait().map_err(|_| "Git 操作失败".to_owned())? {
            break status;
        }
        thread::sleep(Duration::from_millis(10));
    };
    let stdout = stdout_reader
        .join()
        .map_err(|_| "无法读取 Git 输出".to_owned())?
        .map_err(|_| "无法读取 Git 输出".to_owned())?;
    let stderr = stderr_reader
        .join()
        .map_err(|_| "无法读取 Git 错误输出".to_owned())?
        .map_err(|_| "无法读取 Git 错误输出".to_owned())?;
    if timed_out {
        return Err("Git 读取超时，请稍后重试".into());
    }
    Ok(BoundedOutput {
        status,
        stdout,
        stderr,
        stdout_truncated: stdout_overflow.load(Ordering::Acquire),
        stderr_truncated: stderr_overflow.load(Ordering::Acquire),
    })
}

fn read_bounded<R: Read>(
    mut reader: R,
    limit: usize,
    overflow: Arc<AtomicBool>,
) -> std::io::Result<Vec<u8>> {
    let mut output = Vec::with_capacity(limit.min(64 * 1024).saturating_add(1));
    let max_retained = limit.saturating_add(1);
    let mut buffer = [0u8; 8192];
    loop {
        let count = reader.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        let remaining = max_retained.saturating_sub(output.len());
        output.extend_from_slice(&buffer[..count.min(remaining)]);
        if output.len() > limit {
            overflow.store(true, Ordering::Release);
            break;
        }
    }
    Ok(output)
}

fn git_command(root: &Path) -> Command {
    let mut command = Command::new("git");
    command.env_clear();
    for (key, value) in std::env::vars_os() {
        if !key
            .to_string_lossy()
            .to_ascii_uppercase()
            .starts_with("GIT_")
        {
            command.env(key, value);
        }
    }
    command
        .arg("-C")
        .arg(root)
        .arg("--no-pager")
        .arg("--no-optional-locks")
        .arg("--literal-pathspecs")
        .args([
            "-c",
            "core.fsmonitor=false",
            "-c",
            "core.untrackedCache=false",
            "-c",
            "protocol.allow=never",
        ])
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("LC_ALL", "C");
    command
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Result;
    use std::process::Command;

    fn git(root: &Path, args: &[&str]) -> Result<()> {
        let status = Command::new("git")
            .arg("-C")
            .arg(root)
            .args(args)
            .status()?;
        anyhow::ensure!(status.success(), "git command failed: {args:?}");
        Ok(())
    }

    fn init_repo(root: &Path) -> Result<()> {
        fs::create_dir_all(root)?;
        git(root, &["init", "--quiet"])?;
        git(root, &["config", "user.email", "fixture@example.invalid"])?;
        git(root, &["config", "user.name", "Fixture"])?;
        Ok(())
    }

    fn commit_all(root: &Path, message: &str) -> Result<String> {
        git(root, &["add", "--all"])?;
        git(root, &["commit", "--quiet", "-m", message])?;
        let output = Command::new("git")
            .arg("-C")
            .arg(root)
            .args(["rev-parse", "HEAD"])
            .output()?;
        anyhow::ensure!(output.status.success(), "could not resolve fixture commit");
        Ok(String::from_utf8(output.stdout)?.trim().to_owned())
    }

    #[test]
    fn cached_diff_survives_a_deleted_worktree_file() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("project");
        init_repo(&root)?;
        fs::write(root.join("tracked.txt"), "before\n")?;
        commit_all(&root, "initial")?;
        fs::write(root.join("tracked.txt"), "staged\n")?;
        git(&root, &["add", "tracked.txt"])?;
        fs::remove_file(root.join("tracked.txt"))?;
        let patch = diff(&root, "tracked.txt", "staged").map_err(anyhow::Error::msg)?;
        let text = patch["text"].as_str().unwrap();
        assert!(text.contains("-before") && text.contains("+staged"));
        assert!(!root.join("tracked.txt").exists());
        Ok(())
    }

    #[test]
    fn readonly_git_never_runs_clean_process_or_textconv_filters() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("project");
        init_repo(&root)?;
        fs::write(root.join("tracked.txt"), "one\n")?;
        fs::write(
            root.join(".gitattributes"),
            "*.txt filter=fixture diff=fixture\n",
        )?;
        let revision = commit_all(&root, "initial")?;
        for (key, command) in [
            ("filter.fixture.clean", "echo ran > clean-marker"),
            ("filter.fixture.process", "echo ran > process-marker"),
            ("filter.fixture.required", "true"),
            ("diff.fixture.textconv", "echo ran > textconv-marker"),
        ] {
            git(&root, &["config", key, command])?;
        }
        fs::write(root.join("tracked.txt"), "two\n")?;
        let state = status(
            &root,
            StatusOptions {
                section: "all".into(),
                ..Default::default()
            },
        )
        .map_err(anyhow::Error::msg)?;
        assert_eq!(state["available"], true);
        assert_eq!(state["counts"]["unstaged"], 1);
        let patch = diff(&root, "tracked.txt", "unstaged").map_err(anyhow::Error::msg)?;
        assert!(patch["text"].as_str().unwrap().contains("+two"));
        historical_diff(&root, &revision, "tracked.txt").map_err(anyhow::Error::msg)?;
        for marker in ["clean-marker", "process-marker", "textconv-marker"] {
            assert!(
                !root.join(marker).exists(),
                "read-only Git executed {marker}"
            );
        }
        Ok(())
    }

    #[test]
    fn status_and_diff_are_bounded_and_read_only() -> Result<()> {
        if Command::new("git").arg("--version").output().is_err() {
            return Ok(());
        }
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("project");
        fs::create_dir(&root)?;
        git(&root, &["init", "--quiet"])?;
        git(&root, &["config", "user.email", "fixture@example.invalid"])?;
        git(&root, &["config", "user.name", "Fixture"])?;
        fs::write(root.join("tracked.txt"), "one\n")?;
        git(&root, &["add", "tracked.txt"])?;
        git(&root, &["commit", "--quiet", "-m", "initial"])?;
        fs::write(root.join("tracked.txt"), "two\n")?;
        fs::write(root.join("new.txt"), "new\n")?;
        let value = status(
            &root,
            StatusOptions {
                section: "all".into(),
                limit: None,
                ..Default::default()
            },
        )
        .map_err(anyhow::Error::msg)?;
        assert_eq!(value["available"], true);
        assert_eq!(value["counts"]["unstaged"], 1);
        assert_eq!(value["counts"]["untracked"], 1);
        let diff_value = diff(&root, "tracked.txt", "unstaged").map_err(anyhow::Error::msg)?;
        assert_eq!(diff_value["kind"], "diff");
        assert!(diff_value["text"].as_str().unwrap().contains("-one"));
        let untracked = diff(&root, "new.txt", "untracked").map_err(anyhow::Error::msg)?;
        assert!(untracked["text"].as_str().unwrap().contains("+new"));
        assert!(diff(&root, "../outside", "unstaged").is_err());
        assert!(diff(&root, ".git/config", "unstaged").is_err());
        Ok(())
    }

    #[test]
    fn nested_status_preserves_spaces_and_expands_collapsed_directories() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let repository = temp.path();
        init_repo(repository)?;
        let root = repository.join("nested project");
        fs::create_dir(&root)?;
        fs::write(root.join("first name.txt"), "before\n")?;
        fs::write(root.join("old name.txt"), "old\n")?;
        fs::write(root.join("deleted file.txt"), "deleted\n")?;
        commit_all(repository, "seed")?;
        fs::write(root.join("first name.txt"), "after\n")?;
        fs::remove_file(root.join("deleted file.txt"))?;
        git(&root, &["mv", "old name.txt", "new name.txt"])?;
        fs::write(repository.join("outside.txt"), "outside")?;
        fs::create_dir(root.join("new files"))?;
        for number in 0..201 {
            fs::write(root.join(format!("new files/{number}.txt")), "file")?;
        }
        let options = StatusOptions {
            section: "all".into(),
            collapse_untracked: true,
            limit: Some(200),
            ..Default::default()
        };
        let state = status(&root, options.clone()).map_err(anyhow::Error::msg)?;
        assert_eq!(state["scope"], "nested project");
        assert_eq!(state["readOnly"], true);
        assert_eq!(state["total"], 4);
        let rows = state["entries"].as_array().unwrap();
        assert!(
            rows.iter()
                .any(|row| row["path"] == "new name.txt" && row["oldPath"] == "old name.txt")
        );
        assert!(
            rows.iter()
                .any(|row| row["path"] == "new files/" && row["count"] == 201)
        );
        let page = status(
            &root,
            StatusOptions {
                section: "untracked".into(),
                untracked_path: "new files/".into(),
                offset: 200,
                ..options
            },
        )
        .map_err(anyhow::Error::msg)?;
        assert_eq!(page["entries"].as_array().unwrap().len(), 1);
        assert_eq!(page["version"], state["version"]);
        for (name, expected) in [
            ("first name.txt", "+after"),
            ("deleted file.txt", "-deleted"),
        ] {
            let value = diff(&root, name, "unstaged").map_err(anyhow::Error::msg)?;
            assert!(value["text"].as_str().unwrap().contains(expected));
        }
        Ok(())
    }

    #[test]
    fn history_details_and_renames_stay_inside_the_session_scope() -> Result<()> {
        if Command::new("git").arg("--version").output().is_err() {
            return Ok(());
        }
        let temp = tempfile::tempdir()?;
        let repository = temp.path().join("repository");
        let session_root = repository.join("nested");
        init_repo(&repository)?;
        fs::create_dir_all(&session_root)?;
        let initial_content = (0..20)
            .map(|line| format!("line {line}\n"))
            .collect::<String>();
        fs::write(session_root.join("before.txt"), &initial_content)?;
        fs::write(repository.join("outside.txt"), "outside\n")?;
        let root_revision = commit_all(&repository, "root commit")?;

        let root_history = history(&session_root, 40, "current").map_err(anyhow::Error::msg)?;
        assert_eq!(root_history["scope"], "nested");
        assert_eq!(root_history["commits"][0]["id"], root_revision);
        let root_detail =
            commit_detail(&session_root, &root_revision).map_err(anyhow::Error::msg)?;
        assert_eq!(root_detail["entries"].as_array().unwrap().len(), 1);
        assert_eq!(root_detail["entries"][0]["path"], "before.txt");
        assert_eq!(
            root_detail["entries"][0]["oldId"],
            "0".repeat(root_revision.len())
        );
        let root_diff = historical_diff(&session_root, &root_revision, "before.txt")
            .map_err(anyhow::Error::msg)?;
        assert_eq!(root_diff["kind"], "diff");
        assert!(root_diff["text"].as_str().unwrap().contains("+line 0"));
        assert!(historical_diff(&session_root, &root_revision, "../outside.txt").is_err());
        assert!(historical_diff(&session_root, &root_revision, ".git/config").is_err());
        assert!(historical_diff(&session_root, &root_revision, "outside.txt").is_err());

        git(
            &repository,
            &["mv", "nested/before.txt", "nested/after.txt"],
        )?;
        let mut renamed_content = initial_content.clone();
        renamed_content = renamed_content.replace("line 10\n", "changed ten\n");
        fs::write(session_root.join("after.txt"), renamed_content)?;
        fs::write(repository.join("outside.txt"), "outside changed\n")?;
        let rename_revision = commit_all(&repository, "rename in nested scope")?;
        let rename_detail =
            commit_detail(&session_root, &rename_revision).map_err(anyhow::Error::msg)?;
        let rename_entry = &rename_detail["entries"][0];
        assert_eq!(rename_entry["path"], "after.txt");
        assert_eq!(rename_entry["oldPath"], "before.txt");
        let rename_diff = historical_diff(&session_root, &rename_revision, "after.txt")
            .map_err(anyhow::Error::msg)?;
        assert!(
            rename_diff["text"]
                .as_str()
                .unwrap()
                .starts_with("--- before.txt\n+++ after.txt\n")
        );

        let limited = history(&session_root, 1, "all").map_err(anyhow::Error::msg)?;
        assert_eq!(limited["commits"].as_array().unwrap().len(), 1);
        assert_eq!(limited["hasMore"], true);
        assert!(history(&session_root, 0, "all").is_err());
        assert!(history(&session_root, 40, "invalid").is_err());
        assert!(commit_detail(&session_root, &rename_revision[..8]).is_err());

        git(&repository, &["branch", "feature/only-local"])?;
        git(
            &repository,
            &[
                "update-ref",
                "refs/remotes/origin/remote-only",
                &rename_revision,
            ],
        )?;
        let branch_list = branches(&session_root).map_err(anyhow::Error::msg)?;
        let branch_entries = branch_list["branches"].as_array().unwrap();
        assert!(
            branch_entries
                .iter()
                .any(|branch| branch["name"] == "feature/only-local")
        );
        assert!(!branch_entries.iter().any(|branch| {
            branch["name"]
                .as_str()
                .unwrap_or_default()
                .contains("remote-only")
        }));
        assert!(
            branch_entries
                .iter()
                .any(|branch| branch["current"] == true)
        );
        Ok(())
    }

    #[test]
    fn historical_diff_classifies_binary_and_oversized_blobs() -> Result<()> {
        if Command::new("git").arg("--version").output().is_err() {
            return Ok(());
        }
        let temp = tempfile::tempdir()?;
        let repository = temp.path().join("repository");
        init_repo(&repository)?;
        fs::write(
            repository.join("binary.bin"),
            [b't', b'e', b's', b't', 0, 1],
        )?;
        let binary_revision = commit_all(&repository, "binary file")?;
        let binary = historical_diff(&repository, &binary_revision, "binary.bin")
            .map_err(anyhow::Error::msg)?;
        assert_eq!(binary["kind"], "binary");

        fs::write(
            repository.join("large.txt"),
            vec![b'x'; MAX_HISTORY_BLOB + 1],
        )?;
        let large_revision = commit_all(&repository, "large file")?;
        let large = historical_diff(&repository, &large_revision, "large.txt")
            .map_err(anyhow::Error::msg)?;
        assert_eq!(large["kind"], "large");
        Ok(())
    }

    #[test]
    fn history_current_is_empty_before_the_first_commit() -> Result<()> {
        if Command::new("git").arg("--version").output().is_err() {
            return Ok(());
        }
        let temp = tempfile::tempdir()?;
        let repository = temp.path().join("repository");
        init_repo(&repository)?;
        let result = history(&repository, 40, "current").map_err(anyhow::Error::msg)?;
        assert_eq!(result["commits"], json!([]));
        assert_eq!(result["hasMore"], false);
        Ok(())
    }
}
