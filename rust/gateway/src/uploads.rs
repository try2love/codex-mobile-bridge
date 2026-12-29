use bridge_domain::UploadedAttachment;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{SystemTime, UNIX_EPOCH},
};
use uuid::Uuid;

pub(crate) const MAX_FILE_BYTES: usize = 20 * 1024 * 1024;
pub(crate) const MAX_TOTAL_BYTES: u64 = 100 * 1024 * 1024;
pub(crate) const MAX_FILES: usize = 10;
pub(crate) const MAX_THUMB_BYTES: usize = 1024 * 1024;

#[derive(Clone)]
pub(crate) struct UploadStore {
    root: PathBuf,
    lock: Arc<Mutex<()>>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct UploadRecord {
    id: String,
    name: String,
    size: u64,
    sha256: String,
    created_at: u64,
    image: Option<String>,
    path: String,
    thumb: Option<String>,
    thumb_path: Option<String>,
    thumb_sha256: Option<String>,
    thumb_size: Option<u64>,
    thumb_width: Option<u32>,
    thumb_height: Option<u32>,
}

pub(crate) struct Preview {
    pub bytes: Vec<u8>,
    pub mime: String,
    pub sha256: String,
    pub variant: String,
}

impl UploadStore {
    pub(crate) fn deepseek(&self) -> Self {
        Self {
            root: self.root.with_file_name("deepseek-uploads"),
            lock: self.lock.clone(),
        }
    }

    pub(crate) fn antigravity(&self) -> Self {
        Self {
            root: self.root.with_file_name("antigravity-uploads"),
            lock: self.lock.clone(),
        }
    }

    pub(crate) fn new(profile_root: impl AsRef<Path>) -> Self {
        Self {
            root: profile_root.as_ref().join("uploads"),
            lock: Arc::new(Mutex::new(())),
        }
    }

    pub(crate) fn put(
        &self,
        thread: Uuid,
        id: Uuid,
        name: &str,
        bytes: &[u8],
    ) -> Result<serde_json::Value, String> {
        let _guard = self.lock.lock().unwrap_or_else(|error| error.into_inner());
        validate_identity(thread, id)?;
        validate_name(name)?;
        if bytes.is_empty() || bytes.len() > MAX_FILE_BYTES {
            return Err("每个附件需为 1 字节至 20 MB".into());
        }
        let digest = digest(bytes);
        let image = image_type(bytes).map(str::to_owned);
        let (root, directory, internal, meta_path) = self.paths(thread, id, true)?;
        if meta_path.exists() {
            let existing = self.record(thread, id)?;
            if existing.sha256 != digest || existing.name != name {
                return Err("同一附件标识不能用于不同文件".into());
            }
            return Ok(public_record(&existing));
        }
        ensure_private_directory(&directory)?;
        ensure_private_directory(&internal)?;
        ensure_contained(&root, &directory)?;
        let suffix = stored_suffix(name, image.as_deref());
        let path = internal.join(format!("original-{}{suffix}", digest));
        let temporary = internal.join(format!(".upload-{}.part", Uuid::new_v4()));
        if path.exists() {
            let mut existing = open_checked_file(&root, &checked_file(&root, &path)?)?;
            let mut stored = Vec::with_capacity(bytes.len());
            existing
                .read_to_end(&mut stored)
                .map_err(|_| "无法读取附件".to_owned())?;
            if stored != bytes {
                return Err("附件路径冲突".into());
            }
        } else {
            write_private_file(&temporary, bytes)?;
            replace_file(&temporary, &path)?;
        }
        let path = checked_file(&root, &path)?;
        let record = UploadRecord {
            id: id.to_string(),
            name: name.to_owned(),
            size: bytes.len() as u64,
            sha256: digest,
            created_at: now_seconds(),
            image,
            path: path.to_string_lossy().into_owned(),
            thumb: None,
            thumb_path: None,
            thumb_sha256: None,
            thumb_size: None,
            thumb_width: None,
            thumb_height: None,
        };
        self.write_record(&meta_path, &record)?;
        Ok(public_record(&record))
    }

    pub(crate) fn set_thumbnail(
        &self,
        thread: Uuid,
        id: Uuid,
        bytes: &[u8],
        width: u32,
        height: u32,
    ) -> Result<serde_json::Value, String> {
        let _guard = self.lock.lock().unwrap_or_else(|error| error.into_inner());
        validate_identity(thread, id)?;
        if bytes.is_empty() || bytes.len() > MAX_THUMB_BYTES {
            return Err("缩略图需为 1 字节至 1 MB".into());
        }
        if !(1..=8192).contains(&width) || !(1..=8192).contains(&height) {
            return Err("缩略图尺寸无效".into());
        }
        let mime = image_type(bytes)
            .filter(|mime| matches!(*mime, "image/webp" | "image/jpeg" | "image/png"))
            .ok_or_else(|| "缩略图格式无效".to_owned())?;
        let (root, directory, internal, meta_path) = self.paths(thread, id, false)?;
        let mut record = self.record(thread, id)?;
        if record.image.is_none() {
            return Err("只有图片附件可以生成缩略图".into());
        }
        ensure_private_directory(&directory)?;
        ensure_private_directory(&internal)?;
        let suffix = match mime {
            "image/webp" => ".webp",
            "image/jpeg" => ".jpg",
            _ => ".png",
        };
        let file_name = format!("thumb-{}{suffix}", digest(bytes));
        let path = internal.join(&file_name);
        let temporary = internal.join(format!(".thumb-{}.part", Uuid::new_v4()));
        write_private_file(&temporary, bytes)?;
        replace_file(&temporary, &path)?;
        let path = checked_file(&root, &path)?;
        record.thumb = Some(mime.to_owned());
        record.thumb_path = Some(
            path.file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
        );
        record.thumb_sha256 = Some(digest(bytes));
        record.thumb_size = Some(bytes.len() as u64);
        record.thumb_width = Some(width);
        record.thumb_height = Some(height);
        self.write_record(&meta_path, &record)?;
        Ok(public_record(&record))
    }

    pub(crate) fn resolve(
        &self,
        thread: Uuid,
        ids: &[String],
    ) -> Result<Vec<UploadedAttachment>, String> {
        self.resolve_with(thread, ids, |_, _| Ok(()))
    }

    pub(crate) fn resolve_with(
        &self,
        thread: Uuid,
        ids: &[String],
        mut consume: impl FnMut(&UploadedAttachment, &[u8]) -> Result<(), String>,
    ) -> Result<Vec<UploadedAttachment>, String> {
        if ids.len() > MAX_FILES {
            return Err("每条消息最多添加 10 个不同附件".into());
        }
        let mut seen = std::collections::HashSet::new();
        let mut total = 0_u64;
        let mut attachments = Vec::with_capacity(ids.len());
        for value in ids {
            let id = Uuid::parse_str(value).map_err(|_| "附件标识无效".to_owned())?;
            if !seen.insert(id) {
                return Err("每条消息最多添加 10 个不同附件".into());
            }
            let record = self.record(thread, id)?;
            total = total.saturating_add(record.size);
            if total > MAX_TOTAL_BYTES {
                return Err("每条消息的附件总计不能超过 100 MB".into());
            }
            let root = self.paths(thread, id, false)?.0;
            let path = checked_file(&root, Path::new(&record.path))
                .map_err(|_| "附件原文件路径无效".to_owned())?;
            let file =
                open_checked_file(&root, &path).map_err(|_| "附件原文件无法读取".to_owned())?;
            let mut bytes = Vec::with_capacity(record.size.min(MAX_FILE_BYTES as u64) as usize);
            file.take(record.size + 1)
                .read_to_end(&mut bytes)
                .map_err(|_| "附件已不可用，请重新上传".to_owned())?;
            if bytes.len() as u64 != record.size
                || digest(&bytes) != record.sha256
                || image_type(&bytes) != record.image.as_deref()
            {
                return Err("附件已变化，请重新上传".into());
            }
            let attachment = UploadedAttachment {
                id: record.id,
                name: record.name,
                path: path.to_string_lossy().into_owned(),
                size: record.size,
                sha256: record.sha256,
                image_mime: record.image,
            };
            consume(&attachment, &bytes)?;
            attachments.push(attachment);
        }
        Ok(attachments)
    }

    pub(crate) fn preview(&self, thread: Uuid, id: Uuid, variant: &str) -> Result<Preview, String> {
        validate_identity(thread, id)?;
        let record = self.record(thread, id)?;
        if record.image.is_none() {
            return Err("图片附件不存在".into());
        }
        let use_thumb = variant != "original" && record.thumb_path.is_some();
        let (path, expected_size, expected_digest, mime, response_variant) = if use_thumb {
            let internal = self.paths(thread, id, false)?.2;
            (
                internal.join(record.thumb_path.as_deref().unwrap_or_default()),
                record.thumb_size.unwrap_or_default(),
                record
                    .thumb_sha256
                    .as_deref()
                    .unwrap_or_default()
                    .to_owned(),
                record.thumb.as_deref().unwrap_or_default().to_owned(),
                "thumb".to_owned(),
            )
        } else {
            (
                PathBuf::from(&record.path),
                record.size,
                record.sha256.clone(),
                record.image.as_deref().unwrap_or_default().to_owned(),
                if variant == "original" {
                    "original".to_owned()
                } else {
                    "fallback-original".to_owned()
                },
            )
        };
        let root = self.paths(thread, id, false)?.0;
        let path = checked_file(&root, &path).map_err(|_| "图片附件路径无效".to_owned())?;
        let file = open_checked_file(&root, &path).map_err(|_| "图片附件无法读取".to_owned())?;
        let mut bytes = Vec::with_capacity(expected_size.min(MAX_FILE_BYTES as u64) as usize);
        file.take(expected_size + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| "图片附件已不可用，请重新上传".to_owned())?;
        if bytes.len() as u64 != expected_size
            || digest(&bytes) != expected_digest
            || image_type(&bytes) != Some(&mime)
        {
            return Err("图片附件已变化，请重新上传".into());
        }
        Ok(Preview {
            bytes,
            mime,
            sha256: expected_digest,
            variant: response_variant,
        })
    }

    pub(crate) fn image_for_path(&self, thread: Uuid, path: &str) -> Option<serde_json::Value> {
        let thread_root = self.root.join(thread.to_string());
        // Never probe an arbitrary native path (in particular a network share)
        // when matching a private upload. Canonical storage uses verbatim drives.
        let local = |value: &str| PathBuf::from(value.strip_prefix(r"\\?\").unwrap_or(value));
        if !local(path).starts_with(local(thread_root.to_str()?)) {
            return None;
        }
        let canonical = Path::new(path).canonicalize().ok()?;
        for entry in fs::read_dir(thread_root).ok()? {
            let entry = entry.ok()?;
            if entry.path().extension().and_then(|value| value.to_str()) != Some("json")
                || is_link_or_reparse(&entry.path().symlink_metadata().ok()?)
            {
                continue;
            }
            let id = Uuid::parse_str(entry.path().file_stem()?.to_str()?).ok()?;
            let record = self.record(thread, id).ok()?;
            if record.image.is_none() || Path::new(&record.path).canonicalize().ok()? != canonical {
                continue;
            }
            let desktop_id = digest(canonical.to_string_lossy().as_bytes());
            let mut result = json!({
                "type":"localImage",
                "desktopId":desktop_id,
                "uploadId":record.id,
                "name":record.name,
                "mime":record.image
            });
            if let Some(thumb) = record.thumb {
                result["thumb"] = json!(thumb);
            }
            return Some(result);
        }
        None
    }

    pub(crate) fn preview_by_desktop_id(
        &self,
        thread: Uuid,
        desktop_id: &str,
    ) -> Result<Preview, String> {
        if desktop_id.len() != 64
            || !desktop_id
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        {
            return Err("桌面图片标识无效".into());
        }
        let thread_root = self.root.join(thread.to_string());
        for entry in fs::read_dir(thread_root).map_err(|_| "图片引用已失效".to_owned())? {
            let entry = entry.map_err(|_| "图片引用已失效".to_owned())?;
            let meta_path = entry.path();
            if meta_path.extension().and_then(|value| value.to_str()) != Some("json")
                || is_link_or_reparse(
                    &meta_path
                        .symlink_metadata()
                        .map_err(|_| "图片引用已失效".to_owned())?,
                )
            {
                continue;
            }
            let Some(stem) = meta_path.file_stem().and_then(|value| value.to_str()) else {
                continue;
            };
            let Ok(id) = Uuid::parse_str(stem) else {
                continue;
            };
            let Ok(record) = self.record(thread, id) else {
                continue;
            };
            let path = Path::new(&record.path);
            if record.image.is_some()
                && path.canonicalize().ok().is_some_and(|canonical| {
                    digest(canonical.to_string_lossy().as_bytes()) == desktop_id
                })
            {
                return self.preview(thread, id, "original");
            }
        }
        Err("图片引用已失效".into())
    }

    fn record(&self, thread: Uuid, id: Uuid) -> Result<UploadRecord, String> {
        validate_identity(thread, id)?;
        let (root, _, internal, meta_path) = self.paths(thread, id, false)?;
        let metadata =
            fs::symlink_metadata(&meta_path).map_err(|_| "附件已不可用，请重新上传".to_owned())?;
        if is_link_or_reparse(&metadata) || !metadata.is_file() {
            return Err("附件记录无效".into());
        }
        let mut record: UploadRecord = serde_json::from_slice(
            &fs::read(&meta_path).map_err(|_| "附件已不可用，请重新上传".to_owned())?,
        )
        .map_err(|_| "附件记录无效".to_owned())?;
        if record.id != id.to_string()
            || validate_name(&record.name).is_err()
            || record.size == 0
            || record.size > MAX_FILE_BYTES as u64
            || !valid_digest(&record.sha256)
            || record.image.as_deref().is_some_and(|mime| {
                !matches!(
                    mime,
                    "image/png" | "image/jpeg" | "image/gif" | "image/webp"
                )
            })
        {
            return Err("附件路径无效".into());
        }
        let internal_path = internal.join(format!(
            "original-{}{}",
            record.sha256,
            stored_suffix(&record.name, record.image.as_deref())
        ));
        let checked =
            checked_file(&root, &internal_path).map_err(|_| "附件原文件不可用".to_owned())?;
        record.path = checked.to_string_lossy().into_owned();
        let thumbnail_fields = (
            record.thumb.as_deref(),
            record.thumb_path.as_deref(),
            record.thumb_sha256.as_deref(),
            record.thumb_size,
            record.thumb_width,
            record.thumb_height,
        );
        match thumbnail_fields {
            (None, None, None, None, None, None) => {}
            (Some(mime), Some(path), Some(sha256), Some(size), Some(width), Some(height)) => {
                let suffix = match mime {
                    "image/webp" => ".webp",
                    "image/jpeg" => ".jpg",
                    "image/png" => ".png",
                    _ => return Err("附件缩略图记录无效".into()),
                };
                let expected = format!("thumb-{sha256}{suffix}");
                if !valid_digest(sha256)
                    || path != expected
                    || size == 0
                    || size > MAX_THUMB_BYTES as u64
                    || !(1..=8192).contains(&width)
                    || !(1..=8192).contains(&height)
                {
                    return Err("附件缩略图记录无效".into());
                }
                record.thumb_path = Some(expected);
            }
            _ => return Err("附件缩略图记录无效".into()),
        }
        Ok(record)
    }

    fn paths(
        &self,
        thread: Uuid,
        id: Uuid,
        create_root: bool,
    ) -> Result<(PathBuf, PathBuf, PathBuf, PathBuf), String> {
        let root = self.root.clone();
        if create_root || root.exists() {
            ensure_private_directory(&root)?;
        }
        let root = root
            .canonicalize()
            .map_err(|_| "附件目录不可用".to_owned())?;
        let thread_root = root.join(thread.to_string());
        let directory = thread_root.join(id.to_string());
        let internal = directory.join("internal");
        let meta = thread_root.join(format!("{id}.json"));
        for path in [&thread_root, &directory, &internal] {
            if path.exists() {
                ensure_private_directory(path)?;
                ensure_contained(&root, path)?;
            } else if create_root && path == &thread_root {
                ensure_private_directory(path)?;
            }
        }
        Ok((root, directory, internal, meta))
    }

    fn write_record(&self, path: &Path, record: &UploadRecord) -> Result<(), String> {
        let bytes = serde_json::to_vec(record).map_err(|_| "附件记录无效".to_owned())?;
        let temporary = path.with_extension(format!("{}.tmp", Uuid::new_v4()));
        write_private_file(&temporary, &bytes)?;
        replace_file(&temporary, path)
    }
}

fn public_record(record: &UploadRecord) -> Value {
    let mut value = json!({
        "id":record.id,
        "name":record.name,
        "size":record.size
    });
    if let Some(image) = &record.image {
        value["image"] = json!(image);
    }
    if let Some(thumb) = &record.thumb {
        value["thumb"] = json!(thumb);
        value["thumbWidth"] = json!(record.thumb_width);
        value["thumbHeight"] = json!(record.thumb_height);
    }
    value
}

fn validate_identity(thread: Uuid, id: Uuid) -> Result<(), String> {
    if thread.is_nil() || id.is_nil() {
        return Err("附件标识无效".into());
    }
    Ok(())
}

fn validate_name(name: &str) -> Result<(), String> {
    if name.is_empty()
        || name.len() > 200
        || name == "."
        || name == ".."
        || name
            .chars()
            .any(|character| character.is_control() || matches!(character, '/' | '\\'))
    {
        return Err("文件名无效".into());
    }
    Ok(())
}

pub(crate) fn stored_suffix(name: &str, mime: Option<&str>) -> String {
    let known = match mime {
        Some("image/png") => Some(".png"),
        Some("image/jpeg") => Some(".jpg"),
        Some("image/gif") => Some(".gif"),
        Some("image/webp") => Some(".webp"),
        _ => None,
    };
    known.map(str::to_owned).unwrap_or_else(|| {
        let suffix = Path::new(name)
            .extension()
            .and_then(|value| value.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        if !suffix.is_empty()
            && suffix.len() <= 16
            && suffix.bytes().all(|byte| byte.is_ascii_alphanumeric())
        {
            format!(".{suffix}")
        } else {
            ".bin".into()
        }
    })
}

pub(crate) fn image_type(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if bytes.starts_with(b"\xff\xd8\xff") {
        Some("image/jpeg")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12).is_some_and(|marker| marker == b"WEBP")
    {
        Some("image/webp")
    } else {
        None
    }
}

fn digest(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn valid_digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn now_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn is_link_or_reparse(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        metadata.file_type().is_symlink() || metadata.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        metadata.file_type().is_symlink()
    }
}

fn ensure_private_directory(path: &Path) -> Result<(), String> {
    if path.exists() {
        let metadata = fs::symlink_metadata(path).map_err(|_| "附件目录不可用".to_owned())?;
        if is_link_or_reparse(&metadata) || !metadata.is_dir() {
            return Err("附件目录路径无效".into());
        }
    } else {
        fs::create_dir(path).map_err(|_| "无法创建附件目录".to_owned())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(path, fs::Permissions::from_mode(0o700))
                .map_err(|_| "无法保护附件目录".to_owned())?;
        }
    }
    Ok(())
}

fn ensure_contained(root: &Path, target: &Path) -> Result<(), String> {
    let canonical = target
        .canonicalize()
        .map_err(|_| "附件路径无效".to_owned())?;
    if !canonical.starts_with(root) {
        return Err("附件路径无效".into());
    }
    Ok(())
}

fn checked_file(root: &Path, path: &Path) -> Result<PathBuf, String> {
    let metadata = fs::symlink_metadata(path).map_err(|_| "附件已不可用，请重新上传".to_owned())?;
    if is_link_or_reparse(&metadata) || !metadata.is_file() {
        return Err("附件路径无效".into());
    }
    let canonical = path
        .canonicalize()
        .map_err(|_| "附件已不可用，请重新上传".to_owned())?;
    if !canonical.starts_with(root) {
        return Err("附件路径无效".into());
    }
    Ok(canonical)
}

fn open_checked_file(root: &Path, path: &Path) -> Result<File, String> {
    let file = bridge_platform::open_readonly_file_nofollow(path)
        .map_err(|_| "附件已不可用，请重新上传".to_owned())?;
    let opened = bridge_platform::opened_file_path(&file).map_err(|_| "附件路径无效".to_owned())?;
    let canonical = path.canonicalize().map_err(|_| "附件路径无效".to_owned())?;
    let canonical_root = root.canonicalize().map_err(|_| "附件路径无效".to_owned())?;
    if !opened.starts_with(&canonical_root) || opened != canonical {
        return Err("附件路径无效".into());
    }
    let metadata = file
        .metadata()
        .map_err(|_| "附件已不可用，请重新上传".to_owned())?;
    if is_link_or_reparse(&metadata) || !metadata.is_file() {
        return Err("附件路径无效".into());
    }
    Ok(file)
}

fn write_private_file(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    let mut file = options
        .open(path)
        .map_err(|_| "无法创建附件文件".to_owned())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(fs::Permissions::from_mode(0o600))
            .map_err(|_| "无法保护附件文件".to_owned())?;
    }
    file.write_all(bytes)
        .and_then(|()| file.sync_all())
        .map_err(|_| "无法保存附件".to_owned())
}

#[cfg(not(windows))]
fn replace_file(source: &Path, target: &Path) -> Result<(), String> {
    fs::rename(source, target).map_err(|_| "无法保存附件".to_owned())
}

#[cfg(windows)]
fn replace_file(source: &Path, target: &Path) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{
        MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW,
    };
    let source = source
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect::<Vec<_>>();
    let target = target
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect::<Vec<_>>();
    let result = unsafe {
        MoveFileExW(
            source.as_ptr(),
            target.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    };
    if result == 0 {
        Err("无法保存附件".into())
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png() -> Vec<u8> {
        b"\x89PNG\r\n\x1a\nfixture".to_vec()
    }

    #[test]
    fn uploads_are_private_scoped_idempotent_and_resolved_with_hashes() {
        let directory = tempfile::tempdir().unwrap();
        let store = UploadStore::new(directory.path());
        let thread = Uuid::new_v4();
        let id = Uuid::new_v4();
        let bytes = png();
        let stored = store.put(thread, id, "图.png", &bytes).unwrap();
        assert_eq!(stored["image"], "image/png");
        assert_eq!(store.put(thread, id, "图.png", &bytes).unwrap(), stored);
        assert!(store.put(thread, id, "other.png", &bytes).is_err());
        let resolved = store.resolve(thread, &[id.to_string()]).unwrap();
        assert_eq!(resolved[0].image_mime.as_deref(), Some("image/png"));
        assert_eq!(resolved[0].sha256, digest(&bytes));
        assert!(store.resolve(Uuid::new_v4(), &[id.to_string()]).is_err());
        let preview = store.preview(thread, id, "original").unwrap();
        assert_eq!(preview.bytes, bytes);
        assert_eq!(preview.mime, "image/png");
    }

    #[test]
    fn stored_paths_are_derived_from_thread_and_upload_identity() {
        let directory = tempfile::tempdir().unwrap();
        let store = UploadStore::new(directory.path());
        let thread = Uuid::new_v4();
        let other_thread = Uuid::new_v4();
        let id = Uuid::new_v4();
        let other_id = Uuid::new_v4();
        let first_bytes = b"first upload";
        let other_bytes = b"another upload";
        store.put(thread, id, "first.txt", first_bytes).unwrap();
        store
            .put(other_thread, other_id, "other.txt", other_bytes)
            .unwrap();

        let (_, _, _, metadata_path) = store.paths(thread, id, false).unwrap();
        let mut record = store.record(thread, id).unwrap();
        record.path = store.record(other_thread, other_id).unwrap().path;
        store.write_record(&metadata_path, &record).unwrap();

        let resolved = store.resolve(thread, &[id.to_string()]).unwrap();
        assert_eq!(resolved[0].sha256, digest(first_bytes));
        assert_ne!(resolved[0].sha256, digest(other_bytes));
    }

    #[test]
    fn upload_and_thumbnail_limits_and_names_fail_closed() {
        let directory = tempfile::tempdir().unwrap();
        let store = UploadStore::new(directory.path());
        let thread = Uuid::new_v4();
        assert!(
            store
                .put(thread, Uuid::new_v4(), "../escape.txt", b"x")
                .is_err()
        );
        assert!(store.put(thread, Uuid::new_v4(), "empty", b"").is_err());
        assert!(
            store
                .put(
                    thread,
                    Uuid::new_v4(),
                    "large",
                    &vec![0; MAX_FILE_BYTES + 1]
                )
                .is_err()
        );
        let id = Uuid::new_v4();
        store.put(thread, id, "image.png", &png()).unwrap();
        assert!(store.set_thumbnail(thread, id, b"bad", 1, 1).is_err());
        assert!(
            store
                .set_thumbnail(thread, id, b"RIFF0000WEBPthumb", 0, 1)
                .is_err()
        );
        let value = store
            .set_thumbnail(thread, id, b"RIFF0000WEBPthumb", 16, 12)
            .unwrap();
        assert_eq!(value["thumb"], "image/webp");
        assert_eq!(store.preview(thread, id, "thumb").unwrap().variant, "thumb");
        assert_eq!(
            store.preview(thread, id, "original").unwrap().variant,
            "original"
        );
    }

    #[test]
    fn send_resolution_rejects_duplicate_ids_and_total_overflow() {
        let directory = tempfile::tempdir().unwrap();
        let store = UploadStore::new(directory.path());
        let thread = Uuid::new_v4();
        let first = Uuid::new_v4();
        let second = Uuid::new_v4();
        store.put(thread, first, "a.txt", b"a").unwrap();
        assert!(
            store
                .resolve(thread, &[first.to_string(), first.to_string()])
                .is_err()
        );
        store
            .put(thread, second, "b.txt", &vec![b'x'; MAX_FILE_BYTES])
            .unwrap();
        let ids = std::iter::repeat_n(first.to_string(), 6)
            .chain(std::iter::repeat_n(second.to_string(), 5))
            .collect::<Vec<_>>();
        assert!(store.resolve(thread, &ids).is_err());
    }
}
