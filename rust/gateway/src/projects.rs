use crate::creation::{CreationFactory, CreationSession};
use bridge_platform::{LocalDirectoryIdentity, inspect_local_directory};
use bridge_storage::ProjectEntry;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs,
    path::{Component, Path, PathBuf},
    sync::Arc,
    time::Duration,
};

const MAX_PROJECT_ROOTS: usize = 200;
const MAX_BROWSED_DIRECTORIES: usize = 5_000;

#[cfg(windows)]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetDriveTypeW(root_path_name: *const u16) -> u32;
    fn GetLogicalDrives() -> u32;
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct NativeProject {
    pub key: String,
    pub id: String,
    pub name: String,
    pub cwd: PathBuf,
    pub identity: LocalDirectoryIdentity,
}

pub(crate) async fn list_trusted_local_projects(
    factory: &dyn CreationFactory,
    slots: &Arc<tokio::sync::Semaphore>,
    codex_home: PathBuf,
) -> Result<Vec<NativeProject>, String> {
    let _slot = slots
        .clone()
        .try_acquire_owned()
        .map_err(|_| "Codex 正在处理其他操作，请稍后再试".to_owned())?;
    let runtime = factory.select(codex_home.clone()).await?;
    let mut app = factory
        .launch(&runtime, &codex_home)
        .await
        .map_err(|error| format!("无法连接本机 Codex App 项目列表：{error:?}"))?;
    let result = async {
        let raw = enumerate_projects(app.as_mut()).await?;
        let mut projects = Vec::new();
        for row in raw {
            for root in row.roots {
                let Ok(identity) = inspect_local_directory(&root) else {
                    continue;
                };
                let trusted = app_config_is_trusted(app.as_mut(), &identity.canonical_path)
                    .await
                    .unwrap_or(false);
                if !trusted {
                    continue;
                }
                let cwd = PathBuf::from(&identity.canonical_path);
                projects.push(NativeProject {
                    key: project_key(&row.id, &identity),
                    id: row.id.clone(),
                    name: row.name.clone(),
                    cwd,
                    identity,
                });
            }
        }
        projects.sort_by(|first, second| {
            first
                .name
                .to_lowercase()
                .cmp(&second.name.to_lowercase())
                .then_with(|| first.cwd.cmp(&second.cwd))
                .then_with(|| first.id.cmp(&second.id))
        });
        projects.dedup_by(|first, second| first.key == second.key);
        Ok::<_, String>(projects)
    }
    .await;
    let close = app.close().await;
    let projects = result?;
    close.map_err(|error| format!("Codex 项目读取连接未能正常关闭：{error:?}"))?;
    Ok(projects)
}

async fn app_config_is_trusted(app: &mut dyn CreationSession, cwd: &str) -> Result<bool, String> {
    let result = app
        .request("config/read", json!({"cwd":cwd,"includeLayers":true}))
        .await
        .map_err(|error| format!("无法核验 Codex 工作区信任：{error:?}"));
    let result = result?;
    Ok(result["config"]["projects"][cwd]["trust_level"] == "trusted")
}

async fn enumerate_projects(app: &mut dyn CreationSession) -> Result<Vec<RawProject>, String> {
    let mut projects = Vec::new();
    let mut root_count = 0usize;
    let mut cursor: Option<String> = None;
    let mut seen = HashSet::new();
    for _ in 0..100 {
        let response = app
            .request("project/list", json!({"cursor":cursor,"limit":100}))
            .await
            .map_err(|error| format!("无法读取 Codex App 原生项目：{error:?}"))?;
        let rows = response["data"]
            .as_array()
            .ok_or_else(|| "Codex 项目列表响应格式无效".to_owned())?;
        for row in rows {
            let Some(id) = row["id"].as_str().filter(|value| valid_text(value, 512)) else {
                return Err("Codex 项目标识无效".into());
            };
            let Some(name) = row["name"].as_str().filter(|value| valid_text(value, 200)) else {
                return Err("Codex 项目名称无效".into());
            };
            let roots = row["roots"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|root| root["path"].as_str())
                .map(PathBuf::from)
                .collect::<Vec<_>>();
            root_count = root_count.saturating_add(roots.len());
            if root_count > MAX_PROJECT_ROOTS {
                return Err("Codex 项目目录数量超过安全上限".into());
            }
            projects.push(RawProject {
                id: id.to_owned(),
                name: name.to_owned(),
                roots,
            });
        }
        match response.get("nextCursor") {
            None | Some(Value::Null) => return Ok(projects),
            Some(Value::String(next)) if valid_text(next, 512) => {
                if !seen.insert(next.clone()) {
                    return Err("Codex 项目列表游标重复，已停止读取".into());
                }
                cursor = Some(next.clone());
            }
            _ => return Err("Codex 项目列表游标无效".into()),
        }
    }
    Err("Codex 项目列表超过安全分页上限".into())
}

pub(crate) async fn resolve_trusted_local_project(
    factory: &dyn CreationFactory,
    slots: &Arc<tokio::sync::Semaphore>,
    codex_home: PathBuf,
    key: &str,
) -> Result<Option<NativeProject>, String> {
    Ok(list_trusted_local_projects(factory, slots, codex_home)
        .await?
        .into_iter()
        .find(|project| project.key == key))
}

pub(crate) async fn resolve_registered_local_project(
    factory: &dyn CreationFactory,
    slots: &Arc<tokio::sync::Semaphore>,
    codex_home: PathBuf,
    entry: &ProjectEntry,
) -> Result<Option<NativeProject>, String> {
    let Ok(identity) = inspect_local_directory(Path::new(&entry.cwd)) else {
        return Ok(None);
    };
    if identity.canonical_path != entry.cwd || identity.object_id != entry.object_id {
        return Ok(None);
    }
    let matches = list_trusted_local_projects(factory, slots, codex_home)
        .await?
        .into_iter()
        .filter(|project| {
            project.identity.canonical_path == entry.cwd
                && project.identity.object_id == entry.object_id
        })
        .collect::<Vec<_>>();
    let Some(project) = matches.first() else {
        return Ok(None);
    };
    if matches.iter().any(|row| row.id != project.id) {
        return Err("此目录对应多个 Codex App 原生项目，请先在电脑 App 中确认项目归属".into());
    }
    Ok(Some(project.clone()))
}

fn project_key(id: &str, identity: &LocalDirectoryIdentity) -> String {
    let mut digest = Sha256::new();
    digest.update(id.as_bytes());
    digest.update([0]);
    digest.update(identity.canonical_path.as_bytes());
    digest.update([0]);
    digest.update(identity.object_id.as_bytes());
    format!("local|app-server:{}", hex::encode(digest.finalize()))
}

fn valid_text(value: &str, max_length: usize) -> bool {
    !value.is_empty() && value.chars().count() <= max_length && !value.chars().any(char::is_control)
}

struct RawProject {
    id: String,
    name: String,
    roots: Vec<PathBuf>,
}

pub(crate) async fn cli_projects(
    codex: &bridge_codex::Codex,
    registry: &bridge_storage::ProjectRegistry,
) -> Result<Vec<ProjectEntry>, String> {
    // A new home may not have a session index yet. Explicitly registered
    // directories still work without creating an index or opening a daemon.
    let history = codex.cli_project_directories().await.unwrap_or_default();
    let registered = registry.list().map_err(|e| e.to_string())?;
    tokio::task::spawn_blocking(move || {
        let mut entries = Vec::new();
        let mut seen = HashSet::new();
        for entry in registered {
            let Ok(identity) = inspect_selected_local_project(&entry.cwd) else {
                continue;
            };
            if identity.object_id == entry.object_id && identity.canonical_path == entry.cwd {
                seen.insert(entry.key.clone());
                entries.push(entry);
            }
        }
        for cwd in history {
            let Ok(identity) = inspect_selected_local_project(&cwd) else {
                continue;
            };
            if let Ok(entry) = bridge_storage::ProjectRegistry::candidate(
                &identity.canonical_path,
                &identity.object_id,
            ) && seen.insert(entry.key.clone())
            {
                entries.push(entry);
            }
        }
        entries
    })
    .await
    .map_err(|e| e.to_string())
}

pub(crate) fn cli_project_response(entry: &ProjectEntry) -> Value {
    json!({
        "key":format!("cli|{}", entry.key), "host":"local", "type":"cli",
        "name":entry.name, "cwd":entry.cwd, "environment":"cli|local"
    })
}

pub(crate) fn project_response(project: &NativeProject) -> Value {
    json!({
        "key":project.key,
        "type":"desktop",
        "host":"local",
        "hostLabel":"此电脑",
        "name":project.name,
        "cwd":project.identity.canonical_path,
        "environment":"desktop|local",
        "nativeProject":true
    })
}

pub(crate) fn registered_project_response(project: &ProjectEntry, native_project: bool) -> Value {
    json!({
        "key":project.key,
        "type":"desktop",
        "host":"local",
        "hostLabel":"此电脑",
        "name":project.name,
        "cwd":project.cwd,
        "environment":"desktop|local",
        "nativeProject":native_project
    })
}

pub(crate) fn inspect_selected_local_project(path: &str) -> Result<LocalDirectoryIdentity, String> {
    let selected = validate_browse_path(path)?;
    inspect_local_directory(&selected).map_err(|error| format!("项目目录不可用或已变化：{error}"))
}

pub(crate) fn browse_local_project_directories(
    path: Option<&str>,
    hidden: bool,
    name: Option<&str>,
    expected_identity: Option<&Value>,
) -> Result<Value, String> {
    let selected = match path {
        Some(path) => validate_browse_path(path)?,
        None => home_directory()?,
    };
    let mut identity = inspect_local_directory(&selected)
        .map_err(|error| format!("目录不可浏览或已变化：{error}"))?;

    if let Some(name) = name {
        validate_directory_name(name)?;
        let Some(expected_identity) = expected_identity else {
            return Err("当前目录已变化，请刷新后新建".into());
        };
        if !identity_matches(expected_identity, &identity) {
            return Err("当前目录已变化，请刷新后新建".into());
        }
        let parent = PathBuf::from(&identity.canonical_path);
        let current = inspect_local_directory(&selected)
            .map_err(|error| format!("当前目录已变化，请刷新后新建：{error}"))?;
        if !identity_matches(expected_identity, &current) {
            return Err("当前目录已变化，请刷新后新建".into());
        }
        let child = parent.join(name.trim());
        fs::create_dir(&child).map_err(|error| {
            if error.kind() == std::io::ErrorKind::AlreadyExists {
                "文件夹已存在，请刷新后选择".to_owned()
            } else {
                format!("无法创建文件夹：{error}")
            }
        })?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&child, fs::Permissions::from_mode(0o700))
                .map_err(|error| format!("无法设置新文件夹权限：{error}"))?;
        }
        let created = inspect_local_directory(&child)
            .map_err(|error| format!("新建文件夹不可用：{error}"))?;
        let parent_after = inspect_local_directory(&selected)
            .map_err(|error| format!("当前目录已变化，请刷新后重试：{error}"))?;
        if !identity_matches(expected_identity, &parent_after)
            || Path::new(&created.canonical_path).parent() != Some(parent.as_path())
        {
            return Err("当前目录已变化，请刷新后重试".into());
        }
        identity = created;
    } else if let Some(expected_identity) = expected_identity
        && !identity_matches(expected_identity, &identity)
    {
        return Err("当前目录已变化，请刷新后重试".into());
    }

    let directory = PathBuf::from(&identity.canonical_path);
    let mut directories = Vec::new();
    for entry in fs::read_dir(&directory).map_err(|error| format!("无法浏览此目录：{error}"))?
    {
        let entry = entry.map_err(|error| format!("无法读取目录项：{error}"))?;
        let file_name = entry.file_name();
        let Some(name) = file_name.to_str() else {
            continue;
        };
        if name.is_empty()
            || name.chars().any(char::is_control)
            || (!hidden && name.starts_with('.'))
        {
            continue;
        }
        let file_type = match entry.file_type() {
            Ok(file_type) => file_type,
            Err(_) => continue,
        };
        if file_type.is_symlink() || !file_type.is_dir() {
            continue;
        }
        if inspect_local_directory(&entry.path()).is_err() {
            continue;
        }
        directories.push(json!({"name":name,"path":entry.path()}));
        if directories.len() > MAX_BROWSED_DIRECTORIES {
            return Err("此目录的子文件夹数量超过安全上限".into());
        }
    }
    directories.sort_by(|first, second| {
        first["name"]
            .as_str()
            .unwrap_or_default()
            .to_lowercase()
            .cmp(&second["name"].as_str().unwrap_or_default().to_lowercase())
            .then_with(|| first["name"].as_str().cmp(&second["name"].as_str()))
    });

    let current = inspect_local_directory(&directory)
        .map_err(|error| format!("当前目录已变化，请刷新后重试：{error}"))?;
    if current.object_id != identity.object_id {
        return Err("当前目录已变化，请刷新后重试".into());
    }
    let parent = directory.parent().map(Path::to_path_buf);
    Ok(json!({
        "path":identity.canonical_path,
        "parent":parent,
        "home":home_directory()?.to_string_lossy(),
        "roots":local_roots(),
        "identity":identity.object_id,
        "directories":directories
    }))
}

fn identity_matches(expected: &Value, current: &LocalDirectoryIdentity) -> bool {
    if expected.as_str() == Some(&current.object_id) {
        return true;
    }
    let Some(object) = expected.as_object() else {
        return false;
    };
    if object.len() != 3 {
        return false;
    }
    let Some(path) = object.get("cwd").and_then(Value::as_str) else {
        return false;
    };
    let Some(device) = object.get("device").and_then(Value::as_u64) else {
        return false;
    };
    let Some(inode) = object.get("inode").and_then(Value::as_u64) else {
        return false;
    };
    const MAX_SAFE_INTEGER: u64 = 9_007_199_254_740_991;
    if device > MAX_SAFE_INTEGER || inode > MAX_SAFE_INTEGER {
        return false;
    }
    if !same_path(path, &current.canonical_path) {
        return false;
    }
    identity_numbers(&current.object_id) == Some((device, inode))
}

#[cfg(windows)]
fn same_path(first: &str, second: &str) -> bool {
    first.eq_ignore_ascii_case(second)
}

#[cfg(not(windows))]
fn same_path(first: &str, second: &str) -> bool {
    first == second
}

fn identity_numbers(object_id: &str) -> Option<(u64, u64)> {
    let mut parts = object_id.split(':');
    match parts.next()? {
        "unix" | "windows" => {
            let first = u64::from_str_radix(parts.next()?, 16).ok()?;
            let second = u64::from_str_radix(parts.next()?, 16).ok()?;
            parts.next().is_none().then_some((first, second))
        }
        _ => None,
    }
}

fn validate_browse_path(value: &str) -> Result<PathBuf, String> {
    if value.is_empty() || value.chars().count() > 4096 || value.chars().any(char::is_control) {
        return Err("目录路径无效".into());
    }
    #[cfg(windows)]
    if value.starts_with("\\\\")
        || value.starts_with("//")
        || value.chars().skip(2).any(|character| character == ':')
    {
        return Err("请使用此电脑的本地目录".into());
    }
    let path = PathBuf::from(value);
    if !path.is_absolute()
        || path
            .components()
            .any(|component| component == Component::ParentDir)
    {
        return Err("请使用不含 .. 的绝对路径".into());
    }
    #[cfg(windows)]
    if !windows_path_is_local(&path) {
        return Err("请使用此电脑的本地目录".into());
    }
    Ok(path)
}

fn validate_directory_name(value: &str) -> Result<(), String> {
    let trimmed = value.trim();
    if trimmed.is_empty()
        || trimmed.chars().count() > 200
        || matches!(trimmed, "." | "..")
        || trimmed.chars().any(char::is_control)
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains(':')
    {
        return Err("请输入有效的文件夹名称，不含路径分隔符".into());
    }
    #[cfg(windows)]
    if trimmed.ends_with('.') || trimmed.ends_with(' ') {
        return Err("请输入有效的文件夹名称".into());
    }
    Ok(())
}

fn home_directory() -> Result<PathBuf, String> {
    let value = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .ok_or_else(|| "无法确定当前用户目录".to_owned())?;
    let path = PathBuf::from(value);
    if !path.is_absolute() {
        return Err("当前用户目录不是绝对路径".into());
    }
    Ok(path)
}

#[cfg(unix)]
fn local_roots() -> Value {
    json!([{"name":"/","path":"/"}])
}

#[cfg(windows)]
fn local_roots() -> Value {
    let drives = unsafe { GetLogicalDrives() };
    let mut roots = Vec::new();
    for index in 0..26 {
        if drives & (1 << index) == 0 {
            continue;
        }
        let letter = char::from(b'A' + index as u8);
        let root = format!("{letter}:\\");
        let wide = root.encode_utf16().chain([0]).collect::<Vec<_>>();
        let drive_type = unsafe { GetDriveTypeW(wide.as_ptr()) };
        if matches!(drive_type, 2 | 3) {
            roots.push(json!({"name":format!("{letter}:"),"path":root}));
        }
    }
    Value::Array(roots)
}

#[cfg(windows)]
fn windows_path_is_local(path: &Path) -> bool {
    let Some(Component::Prefix(prefix)) = path.components().next() else {
        return false;
    };
    let std::path::Prefix::Disk(drive) = prefix.kind() else {
        return false;
    };
    let root = format!("{}:\\", char::from(drive));
    let wide = root.encode_utf16().chain([0]).collect::<Vec<_>>();
    matches!(unsafe { GetDriveTypeW(wide.as_ptr()) }, 2 | 3)
}

pub(crate) async fn project_schema_supported(executable: PathBuf) -> Result<bool, String> {
    let folder = tempfile::tempdir().map_err(|error| error.to_string())?;
    let mut command = tokio::process::Command::new(executable);
    command
        .args([
            "app-server",
            "generate-json-schema",
            "--experimental",
            "--out",
        ])
        .arg(folder.path())
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
    #[cfg(windows)]
    command.creation_flags(0x0800_0000);
    let mut child = command.spawn().map_err(|error| error.to_string())?;
    let status = match tokio::time::timeout(Duration::from_secs(30), child.wait()).await {
        Ok(Ok(status)) => status,
        Ok(Err(error)) => {
            let _ = child.kill().await;
            let _ = child.wait().await;
            return Err(error.to_string());
        }
        Err(_) => {
            let _ = child.kill().await;
            let _ = child.wait().await;
            return Ok(false);
        }
    };
    if !status.success() {
        return Ok(false);
    }
    let thread_start = find_schema(folder.path(), "ThreadStartParams")?;
    let project_list = find_schema(folder.path(), "ProjectListResponse")?;
    Ok(thread_start["properties"]["projectId"].is_object()
        && project_list["properties"]["data"].is_object())
}

fn find_schema(folder: &std::path::Path, name: &str) -> Result<Value, String> {
    let mut pending = vec![folder.to_path_buf()];
    while let Some(directory) = pending.pop() {
        for entry in std::fs::read_dir(directory).map_err(|error| error.to_string())? {
            let entry = entry.map_err(|error| error.to_string())?;
            let file_type = entry.file_type().map_err(|error| error.to_string())?;
            if file_type.is_dir() {
                pending.push(entry.path());
            } else if file_type.is_file()
                && entry.file_name().to_string_lossy() == format!("{name}.json")
            {
                return serde_json::from_slice(
                    &std::fs::read(entry.path()).map_err(|error| error.to_string())?,
                )
                .map_err(|error| error.to_string());
            }
        }
    }
    Err(format!("Codex runtime omitted {name} schema"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn browser_lists_only_visible_real_directories() -> Result<(), Box<dyn std::error::Error>> {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        fs::create_dir(root.join("visible"))?;
        fs::create_dir(root.join(".hidden"))?;
        fs::write(root.join("file.txt"), b"not read")?;

        let result = browse_local_project_directories(root.to_str(), false, None, None)?;

        let identity = inspect_local_directory(root)?;
        assert_eq!(result["path"], identity.canonical_path);
        assert_eq!(result["identity"], identity.object_id);
        assert_eq!(
            result["directories"]
                .as_array()
                .unwrap()
                .iter()
                .map(|row| row["name"].as_str().unwrap())
                .collect::<Vec<_>>(),
            vec!["visible"]
        );

        let with_hidden = browse_local_project_directories(root.to_str(), true, None, None)?;
        assert_eq!(with_hidden["directories"].as_array().unwrap().len(), 2);
        Ok(())
    }

    #[test]
    fn old_picker_identity_objects_with_unsafe_js_integers_are_rejected()
    -> Result<(), Box<dyn std::error::Error>> {
        let temp = tempfile::tempdir()?;
        let identity = inspect_local_directory(temp.path())?;
        let legacy = json!({
            "cwd":identity.canonical_path,
            "device":1,
            "inode":9_007_199_254_740_992_u64
        });
        assert!(!identity_matches(&legacy, &identity));
        Ok(())
    }

    #[test]
    fn creating_a_directory_requires_the_current_parent_identity()
    -> Result<(), Box<dyn std::error::Error>> {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        let root_identity = inspect_local_directory(root)?;
        let identity = json!(root_identity.object_id);

        let result = browse_local_project_directories(
            root.to_str(),
            false,
            Some("created"),
            Some(&identity),
        )?;

        assert_eq!(
            result["path"],
            inspect_local_directory(&root.join("created"))?.canonical_path
        );
        assert!(
            browse_local_project_directories(
                root.to_str(),
                false,
                Some("created"),
                Some(&identity)
            )
            .is_err()
        );
        assert!(
            browse_local_project_directories(
                root.to_str(),
                false,
                Some("../escape"),
                Some(&identity)
            )
            .is_err()
        );
        assert!(
            browse_local_project_directories(
                root.to_str(),
                false,
                Some("bad\u{0007}name"),
                Some(&identity)
            )
            .is_err()
        );
        Ok(())
    }

    #[test]
    fn changed_directory_identity_and_invalid_paths_are_rejected()
    -> Result<(), Box<dyn std::error::Error>> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("workspace");
        fs::create_dir(&root)?;
        let root_identity = inspect_local_directory(&root)?;
        let (device, inode) = identity_numbers(&root_identity.object_id).unwrap();
        let identity = json!({
            "cwd":root_identity.canonical_path,
            "device":device,
            "inode":inode
        });
        let moved = temp.path().join("moved-workspace");
        fs::rename(&root, &moved)?;
        fs::create_dir(&root)?;

        assert!(
            browse_local_project_directories(
                root.to_str(),
                false,
                Some("new-child"),
                Some(&identity)
            )
            .is_err()
        );
        assert!(browse_local_project_directories(Some("relative"), false, None, None).is_err());
        assert!(
            browse_local_project_directories(Some("bad\u{0007}path"), false, None, None).is_err()
        );
        let parent_path = format!("{}{}..", temp.path().display(), std::path::MAIN_SEPARATOR);
        assert!(browse_local_project_directories(Some(&parent_path), false, None, None).is_err());
        fs::write(temp.path().join("file"), b"fixture")?;
        assert!(
            browse_local_project_directories(temp.path().join("file").to_str(), false, None, None)
                .is_err()
        );
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn browser_skips_and_rejects_symlink_directories() -> Result<(), Box<dyn std::error::Error>> {
        use std::os::unix::fs::symlink;

        let temp = tempfile::tempdir()?;
        let root = temp.path();
        fs::create_dir(root.join("target"))?;
        symlink(root.join("target"), root.join("link"))?;

        let result = browse_local_project_directories(root.to_str(), false, None, None)?;
        assert_eq!(result["directories"].as_array().unwrap().len(), 1);
        assert!(
            browse_local_project_directories(root.join("link").to_str(), false, None, None)
                .is_err()
        );
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn browser_skips_and_rejects_junction_directories() -> Result<(), Box<dyn std::error::Error>> {
        use std::process::{Command, Stdio};

        let temp = tempfile::tempdir()?;
        let root = temp.path();
        let target = root.join("target");
        let junction = root.join("junction");
        fs::create_dir(&target)?;
        let output = Command::new("cmd.exe")
            .args(["/C", "mklink", "/J"])
            .arg(&junction)
            .arg(&target)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .output()?;
        assert!(output.status.success());

        let result = browse_local_project_directories(root.to_str(), false, None, None)?;
        assert_eq!(result["directories"].as_array().unwrap().len(), 1);
        assert!(browse_local_project_directories(junction.to_str(), false, None, None).is_err());
        assert!(
            browse_local_project_directories(Some("\\\\server\\share"), false, None, None).is_err()
        );
        Ok(())
    }
}
