use base64::{Engine, engine::general_purpose::STANDARD as BASE64};
use bridge_domain::WorkspaceReference;
use bridge_platform::{LocalDirectoryIdentity, inspect_local_directory};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, Metadata},
    io::{Read, Seek, Write},
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

const PAGE_SIZE: usize = 200;
const MAX_PATH_LENGTH: usize = 4096;
const MAX_SEARCH_LENGTH: usize = 200;
const MAX_REFERENCES: usize = 10;
const MAX_PREVIEW: u64 = 512 * 1024;
pub const MAX_DOWNLOAD: u64 = 20 * 1024 * 1024;

#[cfg(windows)]
use std::os::windows::fs::MetadataExt;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReferenceInput {
    pub path: String,
    pub absolute_path: String,
    #[serde(default = "project_scope")]
    pub scope: String,
}

fn project_scope() -> String {
    "project".into()
}

pub fn list(
    root: &Path,
    path: &str,
    hidden: bool,
    search: &str,
    offset: usize,
    sort: &str,
) -> Result<Value, String> {
    if search.chars().count() > MAX_SEARCH_LENGTH || offset > usize::MAX - PAGE_SIZE {
        return Err("目录查询无效".into());
    }
    if !matches!(
        sort,
        "name-asc" | "name-desc" | "modified-asc" | "modified-desc" | "size-asc" | "size-desc"
    ) {
        return Err("目录排序无效".into());
    }
    let (canonical_root, identity) = inspect_root(root)?;
    let relative = parse_relative_path(path, true)?;
    let mut entries = Vec::new();
    for entry in listing_entries(&canonical_root, &relative)? {
        let name = entry.name;
        if name.is_empty()
            || name.starts_with(".bridge-upload-")
            || (!hidden && name.starts_with('.'))
            || !name.to_lowercase().contains(&search.to_lowercase())
            || name.chars().any(char::is_control)
        {
            continue;
        }
        let row_path = relative
            .iter()
            .map(String::as_str)
            .chain(std::iter::once(name.as_str()))
            .collect::<Vec<_>>()
            .join("/");
        if parse_relative_path(&row_path, false).is_err() {
            continue;
        }
        entries.push(json!({
            "name":name,
            "path":row_path,
            "kind":entry.kind,
            "size":entry.size,
            "modified":entry.modified
        }));
    }
    sort_entries(&mut entries, sort);
    let total = entries.len();
    let page = entries
        .into_iter()
        .skip(offset)
        .take(PAGE_SIZE)
        .collect::<Vec<_>>();
    verify_root_identity(&canonical_root, &identity)?;
    let parent = relative
        .len()
        .checked_sub(1)
        .map(|length| relative[..length].join("/"));
    Ok(json!({
        "project":display_absolute_path(&canonical_root)?,
        "path":path,
        "projectPath":path,
        "parentPath":parent,
        "entries":page,
        "total":total,
        "nextOffset":if offset.saturating_add(PAGE_SIZE) < total { Some(offset + PAGE_SIZE) } else { None },
        "sort":sort
    }))
}

struct ListingEntry {
    name: String,
    kind: &'static str,
    size: Option<u64>,
    modified: Option<f64>,
}

#[cfg(unix)]
fn listing_entries(root: &Path, parts: &[String]) -> Result<Vec<ListingEntry>, String> {
    use bridge_platform::secure_fs::{
        directory_entries_nofollow, open_absolute_directory_nofollow, open_directory_at,
    };
    let mut directory =
        open_absolute_directory_nofollow(root).map_err(|_| "无法读取项目目录".to_owned())?;
    for part in parts {
        directory = open_directory_at(&directory, std::ffi::OsStr::new(part))
            .map_err(|_| "项目目录不可用或为符号链接".to_owned())?;
    }
    let entries =
        directory_entries_nofollow(&directory).map_err(|_| "无法读取项目目录".to_owned())?;
    Ok(entries
        .into_iter()
        .filter_map(|entry| {
            Some(ListingEntry {
                name: entry.name.into_string().ok()?,
                kind: if entry.directory {
                    "directory"
                } else if entry.file {
                    "file"
                } else {
                    "blocked"
                },
                size: entry.size,
                modified: entry
                    .modified
                    .and_then(|value| value.duration_since(UNIX_EPOCH).ok())
                    .map(|value| value.as_secs_f64()),
            })
        })
        .collect())
}

#[cfg(not(unix))]
fn listing_entries(root: &Path, parts: &[String]) -> Result<Vec<ListingEntry>, String> {
    let directory = resolve_path(root, parts, true)?;
    let entries = fs::read_dir(directory).map_err(|_| "无法读取项目目录".to_owned())?;
    Ok(entries
        .filter_map(|entry| {
            let entry = entry.ok()?;
            let name = entry.file_name().into_string().ok()?;
            let metadata = fs::symlink_metadata(entry.path()).ok()?;
            let kind = if is_link_or_reparse(&metadata) {
                "blocked"
            } else if metadata.is_dir() {
                "directory"
            } else if metadata.is_file() {
                "file"
            } else {
                "blocked"
            };
            Some(ListingEntry {
                name,
                kind,
                size: (kind == "file").then_some(metadata.len()),
                modified: metadata
                    .modified()
                    .ok()
                    .and_then(|value| value.duration_since(UNIX_EPOCH).ok())
                    .map(|value| value.as_secs_f64()),
            })
        })
        .collect())
}

/// Translate a displayed project path without resolving a caller-supplied
/// absolute path on the host. The normal project walk checks every component.
pub fn linked_file_info(root: &Path, target: &Path) -> Option<Value> {
    let mut path = display_absolute_path(target).ok()?;
    if cfg!(windows) {
        path = path.replace('/', "\\");
    }
    if target.is_absolute() {
        let base = display_absolute_path(root).ok()?;
        if !is_descendant_or_same(&base, &path) {
            return None;
        }
        path = path
            .get(base.len()..)?
            .trim_start_matches(std::path::MAIN_SEPARATOR)
            .to_owned();
    }
    let path = path.replace(std::path::MAIN_SEPARATOR, "/");
    let value = info(root, &path).ok()?;
    (value["kind"] == "file").then_some(value)
}

pub fn info(root: &Path, path: &str) -> Result<Value, String> {
    let (canonical_root, identity) = inspect_root(root)?;
    let relative = parse_relative_path(path, false)?;
    let target = resolve_path(&canonical_root, &relative, false)?;
    let metadata =
        fs::symlink_metadata(&target).map_err(|_| "项目文件不存在或不可用".to_owned())?;
    ensure_regular_file_or_directory(&metadata)?;
    let absolute_path = display_absolute_path(&target)?;
    let name = relative.last().expect("non-empty path");
    let kind = if metadata.is_dir() {
        "directory"
    } else {
        "file"
    };
    verify_root_identity(&canonical_root, &identity)?;
    Ok(json!({
        "name":name,
        "path":path,
        "absolutePath":absolute_path,
        "projectPath":path,
        "kind":kind,
        "size":if kind == "file" { Some(metadata.len()) } else { None }
    }))
}

// A path lookup alone cannot bind the bytes to the checked project. Open without
// following links, check the actual handle, then recheck the root after reading.
fn with_file<T>(
    root: &Path,
    path: &str,
    read: impl FnOnce(&mut fs::File, &Metadata) -> Result<T, String>,
) -> Result<T, String> {
    let (canonical_root, identity) = inspect_root(root)?;
    let relative = parse_relative_path(path, false)?;
    let target = resolve_path(&canonical_root, &relative, false)?;
    let mut file = bridge_platform::open_readonly_file_nofollow(&target)
        .map_err(|_| "文件不可访问，请刷新目录后重试".to_owned())?;
    let opened_path = bridge_platform::opened_file_path(&file)
        .map_err(|_| "文件路径已变化或无法确认".to_owned())?;
    if !same_path(
        &display_absolute_path(&opened_path)?,
        &display_absolute_path(&target)?,
    ) {
        return Err("文件路径已变化或无法确认".into());
    }
    let before = file.metadata().map_err(|_| "文件不可访问".to_owned())?;
    if !before.is_file() || is_link_or_reparse(&before) {
        return Err("仅支持普通文件".into());
    }
    let value = read(&mut file, &before)?;
    let after = file.metadata().map_err(|_| "文件不可访问".to_owned())?;
    if before.len() != after.len() || before.modified().ok() != after.modified().ok() {
        return Err("文件正在变化，请稍后重试".into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if (before.ctime(), before.ctime_nsec()) != (after.ctime(), after.ctime_nsec()) {
            return Err("文件正在变化，请稍后重试".into());
        }
    }
    verify_root_identity(&canonical_root, &identity)?;
    Ok(value)
}

fn read_bytes(
    file: &mut fs::File,
    metadata: &Metadata,
    limit: u64,
) -> Result<Option<Vec<u8>>, String> {
    if metadata.len() > limit {
        return Ok(None);
    }
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    file.take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "文件不可读取".to_owned())?;
    if bytes.len() as u64 != metadata.len() {
        return Err("文件正在变化，请稍后重试".into());
    }
    Ok(Some(bytes))
}

pub(crate) fn bounded_file_tail(
    root: &Path,
    path: &str,
    limit: usize,
) -> Result<(Vec<u8>, bool), String> {
    with_file(root, path, |file, metadata| {
        let offset = metadata.len().saturating_sub(limit as u64);
        file.seek(std::io::SeekFrom::Start(offset))
            .map_err(|_| "文件不可读取".to_owned())?;
        let mut data = Vec::new();
        file.take(limit as u64)
            .read_to_end(&mut data)
            .map_err(|_| "文件不可读取".to_owned())?;
        if data.len() as u64 != metadata.len() - offset {
            return Err("文件正在变化，请稍后重试".into());
        }
        Ok((data, offset > 0))
    })
}

pub(crate) fn bounded_file_bytes(
    root: &Path,
    path: &str,
    limit: usize,
) -> Result<Option<Vec<u8>>, String> {
    with_file(root, path, |file, metadata| {
        read_bytes(file, metadata, limit as u64)
    })
}

pub fn preview(root: &Path, path: &str) -> Result<Value, String> {
    preview_file(root, path, None)
}

/// Native history may use an absolute path or local file URI. Reject remote
/// authorities and traversal before URI normalization can erase them.
pub(crate) fn local_path(uri: &str) -> Option<PathBuf> {
    if uri.starts_with(['\\']) || uri.starts_with("//") || uri.chars().any(char::is_control) {
        return None;
    }
    let path = if uri.starts_with("file://") {
        // URL parsers normalize away parent segments before to_file_path.
        let raw = uri.to_ascii_lowercase().replace("%2e", ".");
        if raw.contains("%2f") || raw.contains("%5c") || raw.split(['/', '\\']).any(|s| s == "..") {
            return None;
        }
        let url = url::Url::parse(uri).ok()?;
        if url.query().is_some() || url.fragment().is_some() || url.host_str().is_some() {
            return None;
        }
        url.to_file_path().ok()?
    } else {
        PathBuf::from(uri)
    };
    let text = path.to_str()?;
    (path.is_absolute()
        && !text.chars().any(char::is_control)
        && !text.starts_with(['\\'])
        && !text.starts_with("//")
        && !path
            .components()
            .any(|part| part == std::path::Component::ParentDir))
    .then_some(path)
}

/// Compare the same spelling on both sides even when the profile uses a
/// canonical Windows drive path and the native record uses a file URI.
pub fn native_image_path(uri: &str, private: &Path) -> Option<PathBuf> {
    let target = local_path(uri)?;
    let profile = display_absolute_path(private).ok()?;
    let name = display_absolute_path(&target).ok()?;
    #[cfg(windows)]
    let name = name.replace('/', std::path::MAIN_SEPARATOR_STR);
    (!is_descendant_or_same(&profile, &name)).then_some(target)
}

/// Only for an exact file independently evidenced by the native session.
/// Arbitrary workspace paths still require the registered project root.
pub fn native_image_bytes(path: &Path, private: &Path) -> Result<Vec<u8>, String> {
    let parent = path.parent().ok_or("图片目录无效")?;
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or("图片名称无效")?;
    // Windows may record an 8.3 alias for a normal directory. Check every
    // component rather than equating a spelling change with a reparse point.
    for dir in parent.ancestors() {
        let metadata = dir.symlink_metadata().map_err(|_| "图片目录不可用")?;
        if !metadata.is_dir() || is_link_or_reparse(&metadata) {
            return Err("图片目录不可用".into());
        }
    }
    let (root, identity) = inspect_root(parent)?;
    let absolute = display_absolute_path(&root)?;
    let private = private.canonicalize().map_err(|_| "网关资料目录不可用")?;
    if is_descendant_or_same(&display_absolute_path(&private)?, &absolute) {
        return Err("图片目录不可用".into());
    }
    let bytes = bounded_file_bytes(&root, name, MAX_DOWNLOAD as usize)?.ok_or("图片超出限制")?;
    verify_root_identity(parent, &identity)?;
    Ok(bytes)
}

pub fn web_image_mime(path: &str) -> Option<&'static str> {
    let extension = Path::new(path)
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or_default();
    match extension.to_ascii_lowercase().as_str() {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "gif" => Some("image/gif"),
        "webp" => Some("image/webp"),
        _ => None,
    }
}

pub fn web_preview(root: &Path, path: &str) -> Result<Value, String> {
    let mut value = preview_file(root, path, web_image_mime(path))?;
    value["downloadable"] = json!(
        value["size"]
            .as_u64()
            .is_some_and(|size| size <= MAX_DOWNLOAD)
    );
    Ok(value)
}

fn preview_file(root: &Path, path: &str, image: Option<&str>) -> Result<Value, String> {
    with_file(root, path, |file, metadata| {
        let modified = metadata
            .modified()
            .ok()
            .and_then(|value| value.duration_since(UNIX_EPOCH).ok())
            .map(|value| value.as_secs_f64());
        let mut result = json!({
            "name": path.rsplit('/').next(), "path": path, "size": metadata.len(),
            "modified": modified, "kind":"binary", "downloadable":false
        });
        let limit = if image.is_some() {
            MAX_DOWNLOAD
        } else {
            MAX_PREVIEW
        };
        let Some(bytes) = read_bytes(file, metadata, limit)? else {
            return Ok(result);
        };
        if let Some(mime) = image {
            result["kind"] = json!("image");
            result["mime"] = json!(mime);
            result["data"] = Value::String(BASE64.encode(bytes));
        } else {
            let text_bytes = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes);
            if !text_bytes.contains(&0)
                && let Ok(text) = std::str::from_utf8(text_bytes)
            {
                result["kind"] = json!("text");
                result["text"] = json!(text);
            }
        }
        Ok(result)
    })
}

pub struct DownloadSnapshot {
    pub file: fs::File,
    pub size: u64,
    pub sha256: String,
}

pub fn download_snapshot(root: &Path, path: &str) -> Result<DownloadSnapshot, String> {
    download_snapshot_with_limit(root, path, MAX_DOWNLOAD)
}

pub fn download_snapshot_with_limit(
    root: &Path,
    path: &str,
    limit: u64,
) -> Result<DownloadSnapshot, String> {
    with_file(root, path, |source, metadata| {
        if metadata.len() > MAX_DOWNLOAD {
            return Err("文件超过 20 MiB 下载限制".into());
        }
        if metadata.len() > limit {
            return Err("文件超过点击下载阈值，请在文件标签页中定位后长按下载。".into());
        }
        // Serve the exact bytes that were hashed even if the source is replaced later.
        let mut snapshot = tempfile::tempfile().map_err(|_| "无法创建下载快照".to_owned())?;
        let mut digest = Sha256::new();
        let mut buffer = [0u8; 64 * 1024];
        let mut size = 0;
        loop {
            let count = source
                .read(&mut buffer)
                .map_err(|_| "文件不可读取".to_owned())?;
            if count == 0 {
                break;
            }
            size += count as u64;
            if size > metadata.len() {
                return Err("文件正在变化，请稍后重试".into());
            }
            digest.update(&buffer[..count]);
            snapshot
                .write_all(&buffer[..count])
                .map_err(|_| "无法保存下载快照".to_owned())?;
        }
        if size != metadata.len() {
            return Err("文件正在变化，请稍后重试".into());
        }
        snapshot
            .rewind()
            .map_err(|_| "无法读取下载快照".to_owned())?;
        Ok(DownloadSnapshot {
            file: snapshot,
            size,
            sha256: hex::encode(digest.finalize()),
        })
    })
}

/// Native Claude Code and Harness use the same trailing @file grammar.
pub fn append_mentions(text: &mut String, files: Vec<WorkspaceReference>) -> Result<(), String> {
    let mut mentions = Vec::with_capacity(files.len());
    for file in files {
        let mut path = file.path;
        if path.contains('"') || path.chars().any(char::is_control) {
            return Err("原生文件引用不支持此路径".into());
        }
        if file.kind == "directory" {
            path.push('/');
        }
        mentions.push(if path.contains(char::is_whitespace) {
            format!("@\"{path}\"")
        } else {
            format!("@{path}")
        });
    }
    if !text.is_empty() && !mentions.is_empty() {
        text.push_str("\n\n");
    }
    text.push_str(&mentions.join("\n"));
    Ok(())
}

pub fn resolve_references(
    root: &Path,
    references: Vec<ReferenceInput>,
) -> Result<Vec<WorkspaceReference>, String> {
    if references.len() > MAX_REFERENCES {
        return Err("每条消息最多添加 10 个不同附件".into());
    }
    let (canonical_root, identity) = inspect_root(root)?;
    let mut output = Vec::with_capacity(references.len());
    let mut seen: Vec<String> = Vec::with_capacity(references.len());
    for reference in references {
        if reference.scope != "project" {
            return Err("当前只支持引用 Codex 项目内文件".into());
        }
        let relative = parse_relative_path(&reference.path, false)?;
        let target = resolve_path(&canonical_root, &relative, false)?;
        let metadata = fs::symlink_metadata(&target)
            .map_err(|_| "文件位置已变化，请重新选择引用文件".to_owned())?;
        ensure_regular_file_or_directory(&metadata)?;
        let absolute_path = display_absolute_path(&target)?;
        if absolute_path != reference.absolute_path {
            return Err("文件位置已变化，请重新选择引用文件".into());
        }
        if seen
            .iter()
            .any(|previous| same_path(previous, &absolute_path))
        {
            return Err("不能重复引用同一文件或目录".into());
        }
        seen.push(absolute_path.clone());
        output.push(WorkspaceReference {
            name: relative.last().expect("non-empty path").clone(),
            path: absolute_path,
            kind: if metadata.is_dir() {
                "directory".into()
            } else {
                "file".into()
            },
            size: metadata.is_file().then_some(metadata.len()),
            image: None,
        });
    }
    verify_root_identity(&canonical_root, &identity)?;
    Ok(output)
}

fn inspect_root(root: &Path) -> Result<(PathBuf, LocalDirectoryIdentity), String> {
    let identity =
        inspect_local_directory(root).map_err(|_| "Codex 项目目录不可用或已变化".to_owned())?;
    let canonical_root = PathBuf::from(&identity.canonical_path)
        .canonicalize()
        .map_err(|_| "Codex 项目目录不可用或已变化".to_owned())?;
    verify_root_identity(&canonical_root, &identity)?;
    Ok((canonical_root, identity))
}

fn verify_root_identity(root: &Path, expected: &LocalDirectoryIdentity) -> Result<(), String> {
    let current = inspect_local_directory(root).map_err(|_| "Codex 项目目录已变化".to_owned())?;
    if current.object_id != expected.object_id
        || !same_path(&current.canonical_path, &expected.canonical_path)
    {
        return Err("Codex 项目目录已变化".into());
    }
    Ok(())
}

fn parse_relative_path(path: &str, allow_empty: bool) -> Result<Vec<String>, String> {
    if path.len() > MAX_PATH_LENGTH
        || path.chars().any(char::is_control)
        || path.contains('\\')
        || path.contains(':')
        || path.starts_with('/')
    {
        return Err("文件路径无效".into());
    }
    if path.is_empty() {
        return if allow_empty {
            Ok(Vec::new())
        } else {
            Err("请选择文件".into())
        };
    }
    let parts = path.split('/').map(str::to_owned).collect::<Vec<_>>();
    if parts
        .iter()
        .any(|part| part.is_empty() || part == "." || part == "..")
    {
        return Err("只能访问当前项目内的文件".into());
    }
    Ok(parts)
}

fn resolve_path(root: &Path, parts: &[String], allow_root: bool) -> Result<PathBuf, String> {
    let mut target = root.to_path_buf();
    for (index, part) in parts.iter().enumerate() {
        target.push(part);
        let metadata =
            fs::symlink_metadata(&target).map_err(|_| "项目文件不存在或不可用".to_owned())?;
        if is_link_or_reparse(&metadata) {
            return Err("暂不支持通过符号链接访问文件".into());
        }
        if index + 1 < parts.len() && !metadata.is_dir() {
            return Err("路径不是项目目录".into());
        }
        if index + 1 == parts.len() && !metadata.is_dir() && !metadata.is_file() {
            return Err("仅支持普通文件或目录".into());
        }
    }
    if parts.is_empty() && !allow_root {
        return Err("请选择文件".into());
    }
    let canonical = target
        .canonicalize()
        .map_err(|_| "项目文件不存在或不可用".to_owned())?;
    let lexical_text = display_absolute_path(&target)?;
    let target_text = display_absolute_path(&canonical)?;
    let root_text = display_absolute_path(root)?;
    if !same_path(&lexical_text, &target_text) {
        return Err("暂不支持通过符号链接访问文件".into());
    }
    if !is_descendant_or_same(&root_text, &target_text) {
        return Err("只能访问当前项目内的文件".into());
    }
    Ok(canonical)
}

fn ensure_regular_file_or_directory(metadata: &Metadata) -> Result<(), String> {
    if is_link_or_reparse(metadata) {
        return Err("暂不支持通过符号链接访问文件".into());
    }
    if !metadata.is_file() && !metadata.is_dir() {
        return Err("仅支持普通文件或目录".into());
    }
    Ok(())
}

pub(crate) fn is_link_or_reparse(metadata: &Metadata) -> bool {
    let symlink = metadata.file_type().is_symlink();
    #[cfg(windows)]
    {
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        symlink || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }
    #[cfg(not(windows))]
    {
        symlink
    }
}

fn display_absolute_path(path: &Path) -> Result<String, String> {
    let path = path
        .to_str()
        .ok_or_else(|| "项目路径无法无损表示".to_owned())?;
    #[cfg(windows)]
    {
        if path.to_ascii_lowercase().starts_with(r"\\?\unc\") {
            return Ok(format!(r"\\{}", &path[8..]));
        }
        if path.starts_with(r"\\?\") {
            return Ok(path.strip_prefix(r"\\?\").unwrap_or(path).to_owned());
        }
    }
    Ok(path.to_owned())
}

fn same_path(first: &str, second: &str) -> bool {
    #[cfg(windows)]
    {
        first.eq_ignore_ascii_case(second)
    }
    #[cfg(not(windows))]
    {
        first == second
    }
}

fn is_descendant_or_same(root: &str, target: &str) -> bool {
    if same_path(root, target) {
        return true;
    }
    #[cfg(windows)]
    {
        let prefix = if root.ends_with('\\') {
            root.to_owned()
        } else {
            format!("{root}\\")
        };
        target
            .get(..prefix.len())
            .is_some_and(|value| value.eq_ignore_ascii_case(&prefix))
    }
    #[cfg(not(windows))]
    {
        Path::new(target).starts_with(Path::new(root))
    }
}

fn sort_entries(entries: &mut [Value], sort: &str) {
    let descending = sort.ends_with("-desc");
    let field = sort.split('-').next().unwrap_or("name");
    entries.sort_by(|first, second| {
        let first_kind = first["kind"].as_str().unwrap_or_default();
        let second_kind = second["kind"].as_str().unwrap_or_default();
        let kind_order = first_kind.ne("directory").cmp(&second_kind.ne("directory"));
        if kind_order != std::cmp::Ordering::Equal {
            return kind_order;
        }
        let primary = match field {
            "modified" => cmp_f64(first["modified"].as_f64(), second["modified"].as_f64()),
            "size" => cmp_u64(first["size"].as_u64(), second["size"].as_u64()),
            _ => first["name"]
                .as_str()
                .unwrap_or_default()
                .to_lowercase()
                .cmp(&second["name"].as_str().unwrap_or_default().to_lowercase()),
        };
        let primary = if descending {
            primary.reverse()
        } else {
            primary
        };
        primary
            .then_with(|| {
                first["name"]
                    .as_str()
                    .unwrap_or_default()
                    .to_lowercase()
                    .cmp(&second["name"].as_str().unwrap_or_default().to_lowercase())
            })
            .then_with(|| {
                first["name"]
                    .as_str()
                    .unwrap_or_default()
                    .cmp(second["name"].as_str().unwrap_or_default())
            })
    });
}

fn cmp_f64(first: Option<f64>, second: Option<f64>) -> std::cmp::Ordering {
    first
        .unwrap_or_default()
        .partial_cmp(&second.unwrap_or_default())
        .unwrap_or(std::cmp::Ordering::Equal)
}

fn cmp_u64(first: Option<u64>, second: Option<u64>) -> std::cmp::Ordering {
    first.unwrap_or_default().cmp(&second.unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Result;

    fn service<T>(value: std::result::Result<T, String>) -> Result<T> {
        value.map_err(anyhow::Error::msg)
    }

    fn input(path: &str, absolute_path: &Path) -> ReferenceInput {
        ReferenceInput {
            path: path.to_owned(),
            absolute_path: display_absolute_path(&absolute_path.canonicalize().unwrap()).unwrap(),
            scope: "project".into(),
        }
    }

    #[test]
    fn list_and_info_return_project_relative_metadata_without_reading_contents() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("project");
        fs::create_dir(&root)?;
        fs::create_dir(root.join("folder"))?;
        fs::write(root.join("hello.txt"), "hello")?;
        fs::write(root.join(".hidden"), "hidden")?;

        let listing = service(list(&root, "", false, "", 0, "name-asc"))?;
        assert_eq!(
            listing["project"],
            service(display_absolute_path(&root.canonicalize()?))?
        );
        assert_eq!(listing["path"], "");
        assert_eq!(listing["entries"].as_array().unwrap().len(), 2);
        assert_eq!(listing["entries"][0]["kind"], "directory");
        assert_eq!(listing["entries"][1]["name"], "hello.txt");

        let value = service(info(&root, "hello.txt"))?;
        assert_eq!(value["projectPath"], "hello.txt");
        assert_eq!(
            value["absolutePath"],
            service(display_absolute_path(
                &root.join("hello.txt").canonicalize()?
            ))?
        );
        assert_eq!(value["size"], 5);
        Ok(())
    }

    #[test]
    fn preview_returns_bounded_utf8_text_and_omits_binary_or_large_content() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("project");
        fs::create_dir(&root)?;
        fs::write(root.join("bom.txt"), b"\xef\xbb\xbfhello")?;
        fs::write(root.join("binary.txt"), b"a\0b")?;
        fs::write(root.join("invalid.txt"), [0xff, 0xfe])?;
        fs::write(root.join("large.txt"), vec![b'x'; MAX_PREVIEW as usize + 1])?;

        let text = service(preview(&root, "bom.txt"))?;
        assert_eq!(text["kind"], "text");
        assert_eq!(text["text"], "hello");
        assert_eq!(text["size"], 8);

        for path in ["binary.txt", "invalid.txt", "large.txt"] {
            let value = service(preview(&root, path))?;
            assert_eq!(value["kind"], "binary", "{path}");
            assert!(value.get("text").is_none(), "{path}");
        }
        Ok(())
    }

    #[test]
    fn immutable_download_and_web_images_share_the_project_file_boundary() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        let bytes = b"\x89PNG\r\n\x1a\nfixture";
        fs::write(root.join("image.PNG"), bytes)?;
        let mut snapshot = service(download_snapshot(root, "image.PNG"))?;
        let web = service(web_preview(root, "image.PNG"))?;
        assert_eq!(web["mime"], "image/png");
        assert_eq!(web["data"], BASE64.encode(bytes));
        assert_eq!(web["downloadable"], true);
        let command = service(preview(root, "image.PNG"))?;
        assert_eq!(command["kind"], "binary");
        assert_eq!(command["downloadable"], false);
        fs::write(root.join("image.PNG"), "replacement")?;
        let mut served = Vec::new();
        snapshot.file.read_to_end(&mut served)?;
        assert_eq!(served, bytes);
        assert_eq!(snapshot.sha256, hex::encode(Sha256::digest(bytes)));
        let oversized = fs::File::create(root.join("oversized.png"))?;
        oversized.set_len(MAX_DOWNLOAD + 1)?;
        let web = service(web_preview(root, "oversized.png"))?;
        assert_eq!(web["downloadable"], false);
        assert!(web.get("data").is_none());
        assert!(download_snapshot(root, "oversized.png").is_err());
        assert!(download_snapshot(root, "../image.PNG").is_err());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(root.join("image.PNG"), root.join("alias"))?;
            assert!(download_snapshot(root, "alias").is_err());
            assert!(web_preview(root, "alias").is_err());
        }
        Ok(())
    }

    #[test]
    fn rejects_traversal_absolute_and_malformed_project_paths() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("project");
        fs::create_dir(&root)?;
        for path in [
            "../secret",
            "folder/../../secret",
            "/etc/passwd",
            "C:\\private",
            "folder//file",
            "folder/./file",
            "folder\\file",
            "file:stream",
            "line\nfeed",
        ] {
            assert!(info(&root, path).is_err(), "{path:?}");
        }
        assert!(list(&root, "../", false, "", 0, "name-asc").is_err());
        assert!(list(&root, "", false, "", 0, "unexpected").is_err());
        Ok(())
    }

    #[test]
    fn references_revalidate_absolute_paths_and_reject_duplicates_and_host_scope() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("project");
        fs::create_dir(&root)?;
        fs::write(root.join("hello.txt"), "hello")?;

        let accepted = service(resolve_references(
            &root,
            vec![input("hello.txt", &root.join("hello.txt"))],
        ))?;
        assert_eq!(accepted[0].name, "hello.txt");
        assert_eq!(
            accepted[0].path,
            service(display_absolute_path(
                &root.join("hello.txt").canonicalize()?
            ))?
        );
        assert_eq!(accepted[0].kind, "file");
        assert_eq!(accepted[0].size, Some(5));
        assert_eq!(accepted[0].image, None);

        let mut wrong_absolute = input("hello.txt", &root.join("hello.txt"));
        wrong_absolute.absolute_path.push_str("-changed");
        assert!(resolve_references(&root, vec![wrong_absolute]).is_err());
        assert!(
            resolve_references(
                &root,
                vec![ReferenceInput {
                    path: "hello.txt".into(),
                    absolute_path: service(display_absolute_path(&root.join("hello.txt")))?,
                    scope: "host".into(),
                }]
            )
            .is_err()
        );
        assert!(
            resolve_references(
                &root,
                vec![
                    input("hello.txt", &root.join("hello.txt")),
                    input("hello.txt", &root.join("hello.txt"))
                ]
            )
            .is_err()
        );
        Ok(())
    }

    #[test]
    fn references_are_limited_to_ten_distinct_items() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("project");
        fs::create_dir(&root)?;
        let mut references = Vec::new();
        for index in 0..11 {
            let name = format!("file-{index}.txt");
            fs::write(root.join(&name), "x")?;
            references.push(input(&name, &root.join(&name)));
        }
        assert!(resolve_references(&root, references).is_err());
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn rejects_symlink_traversal_and_symlink_reference() -> Result<()> {
        use std::os::unix::fs::symlink;

        let temp = tempfile::tempdir()?;
        let root = temp.path().join("project");
        let outside = temp.path().join("outside");
        fs::create_dir(&root)?;
        fs::create_dir(&outside)?;
        fs::write(outside.join("secret.txt"), "secret")?;
        symlink(&outside, root.join("linked-directory"))?;
        symlink(outside.join("secret.txt"), root.join("linked-file"))?;

        assert!(list(&root, "linked-directory", false, "", 0, "name-asc").is_err());
        assert!(info(&root, "linked-file").is_err());
        assert!(preview(&root, "linked-file").is_err());
        let external = bridge_platform::open_readonly_file_nofollow(&outside.join("secret.txt"))?;
        assert_ne!(
            display_absolute_path(
                &bridge_platform::opened_file_path(&external).map_err(anyhow::Error::msg)?,
            )
            .map_err(anyhow::Error::msg)?,
            display_absolute_path(&root.join("linked-file")).map_err(anyhow::Error::msg)?
        );
        assert!(
            resolve_references(
                &root,
                vec![input("linked-file", &outside.join("secret.txt"))]
            )
            .is_err()
        );
        Ok(())
    }
}
