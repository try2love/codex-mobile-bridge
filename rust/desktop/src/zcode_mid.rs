#[cfg(windows)]
use crate::verified_path::windows_directory_identity;
use crate::verified_path::{directory_metadata, is_reparse, read_verified_file};
use anyhow::{Context, Result, ensure};
#[cfg(unix)]
use bridge_platform::secure_fs::effective_uid;
use bridge_platform::{LocalDirectoryIdentity, inspect_local_directory};
use bridge_storage::replace;
use bridge_zcode::{RemoteLink, parse_link};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
};

const MAX_SETTINGS_BYTES: u64 = 1024 * 1024;
const MAX_TELEMETRY_BYTES: u64 = 1024 * 1024;
const MAX_DEVICE_MID_BYTES: usize = 128;

pub(crate) fn read_local_mid(
    legacy_data_dir: Option<&Path>,
    user_home: &Path,
) -> Result<Option<String>> {
    ensure!(user_home.is_absolute(), "默认用户目录必须是绝对路径");
    let configured = read_legacy_desktop_settings(legacy_data_dir)?
        .as_deref()
        .map(configured_data_directory)
        .transpose()?
        .flatten();

    let data_directory = match configured {
        Some(path) => trusted_directory(&path, "ZCode 资料目录")?,
        None => {
            let fallback = user_home.join(".zcode").join("v2");
            let Some(metadata) = directory_metadata(&fallback)? else {
                return Ok(None);
            };
            ensure!(
                metadata.is_dir() && !is_reparse(&metadata),
                "拒绝链接默认 ZCode 资料目录"
            );
            trusted_directory(&fallback, "默认 ZCode 资料目录")?
        }
    };

    let telemetry = PathBuf::from(&data_directory.canonical_path).join("telemetry-state.json");
    let Some(bytes) = read_verified_file(
        &telemetry,
        Some(&data_directory),
        MAX_TELEMETRY_BYTES,
        "ZCode telemetry 状态",
    )?
    else {
        return Ok(None);
    };
    let value: Value = serde_json::from_slice(&bytes).context("ZCode telemetry 状态无效")?;
    let object = value
        .as_object()
        .context("ZCode telemetry 状态必须是 JSON 对象")?;
    let mid = object
        .get("deviceMid")
        .and_then(Value::as_str)
        .context("ZCode telemetry 状态缺少设备标识")?;
    ensure!(valid_mid(mid), "ZCode telemetry 设备标识无效");
    Ok(Some(mid.to_owned()))
}

#[cfg(windows)]
pub(crate) fn read_saved_application(settings: &Value) -> Result<Option<PathBuf>> {
    let Some(path) = configured_application(settings)? else {
        return Ok(None);
    };
    verified_zcode_application(&path)
}

#[cfg(any(windows, test))]
fn configured_application(value: &Value) -> Result<Option<PathBuf>> {
    let object = value.as_object().context("旧桌面设置必须是 JSON 对象")?;
    let discovered = object
        .get("discovered")
        .map(|value| value.as_object().context("旧桌面发现设置无效"))
        .transpose()?;
    let discovered_zcode = discovered
        .and_then(|discovered| discovered.get("zcode"))
        .map(|value| value.as_object().context("旧桌面 ZCode 设置无效"))
        .transpose()?;
    let path = discovered_zcode
        .and_then(|zcode| zcode.get("application").or_else(|| zcode.get("executable")))
        .or_else(|| object.get("zcodeApplication"))
        .or_else(|| {
            object
                .get("zcodePrototype")
                .and_then(Value::as_object)
                .and_then(|zcode| zcode.get("application"))
        });
    path.map(parse_zcode_application).transpose()
}

#[cfg(any(windows, test))]
fn parse_zcode_application(value: &Value) -> Result<PathBuf> {
    let path = parse_data_directory(value)?;
    ensure!(
        path.file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.eq_ignore_ascii_case("ZCode.exe")),
        "旧桌面 ZCode 安装路径不是 ZCode.exe"
    );
    Ok(path)
}

#[cfg(windows)]
fn verified_zcode_application(path: &Path) -> Result<Option<PathBuf>> {
    if !path.is_absolute() {
        return Ok(None);
    }
    let Some(parent) = path.parent() else {
        return Ok(None);
    };
    let parent_identity = match windows_directory_identity(parent) {
        Ok(identity) => identity,
        Err(_) => return Ok(None),
    };
    let configured_parent = PathBuf::from(&parent_identity.canonical_path);
    let Some(name) = path.file_name() else {
        return Ok(None);
    };
    let executable = configured_parent.join(name);
    let metadata = match fs::symlink_metadata(&executable) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    if !metadata.is_file() || is_reparse(&metadata) {
        return Ok(None);
    }
    let Some(resources_identity) = executable
        .parent()
        .and_then(|parent| windows_directory_identity(&parent.join("resources")).ok())
    else {
        return Ok(None);
    };
    let resources = PathBuf::from(resources_identity.canonical_path);
    let app_bundle = resources.join("app.asar");
    let Some(bundle_metadata) = directory_metadata(&app_bundle)? else {
        return Ok(None);
    };
    if !bundle_metadata.is_file() || is_reparse(&bundle_metadata) {
        return Ok(None);
    }
    Ok(Some(executable))
}

pub(crate) fn read_legacy_desktop_settings(
    legacy_data_dir: Option<&Path>,
) -> Result<Option<Vec<u8>>> {
    let Some(legacy_data_dir) = legacy_data_dir else {
        return Ok(None);
    };
    let root = trusted_directory(legacy_data_dir, "旧桌面资料目录")?;
    let root_path = PathBuf::from(&root.canonical_path);
    let settings_directory = root_path.join("desktop-sessions");
    let root_before = inspect_local_directory(&root_path).context("无法重新核验旧桌面资料目录")?;
    ensure!(root_before == root, "旧桌面资料目录身份已经变化");
    let settings_identity = match directory_metadata(&settings_directory)? {
        Some(metadata) => {
            ensure!(
                metadata.is_dir() && !is_reparse(&metadata),
                "拒绝链接旧桌面会话目录"
            );
            let identity =
                inspect_local_directory(&settings_directory).context("无法核验旧桌面会话目录")?;
            let root_after = inspect_local_directory(&root_path).context("旧桌面资料目录已消失")?;
            ensure!(root_after == root, "旧桌面资料目录身份已经变化");
            identity
        }
        None => return Ok(None),
    };
    let settings_path = PathBuf::from(&settings_identity.canonical_path).join("settings.json");
    read_verified_file(
        &settings_path,
        Some(&settings_identity),
        MAX_SETTINGS_BYTES,
        "旧桌面设置",
    )
}

pub(crate) fn verify_link(
    raw: &str,
    legacy_data_dir: Option<&Path>,
    user_home: &Path,
) -> Result<RemoteLink> {
    let link = parse_link(raw).context("ZCode 官方远控链接无效")?;
    let local_mid =
        read_local_mid(legacy_data_dir, user_home)?.context("无法核验本机 ZCode 设备标识")?;
    link.require_local_mid(&local_mid)
        .context("ZCode 官方远控链接与本机设备不匹配")?;
    Ok(link)
}

pub(crate) fn read_saved_link(path: &Path) -> Result<Option<String>> {
    let Some(bytes) = read_verified_file(path, None, MAX_SETTINGS_BYTES, "ZCode 官方链接配置")?
    else {
        return Ok(None);
    };
    let value: Value = serde_json::from_slice(&bytes).context("ZCode 官方链接配置无效")?;
    let fields = value
        .as_object()
        .context("ZCode 官方链接配置必须是 JSON 对象")?;
    ensure!(
        fields.len() == 1 && fields.contains_key("link"),
        "ZCode 官方链接配置包含不支持的字段"
    );
    let link = fields["link"].as_str().context("ZCode 官方链接配置无效")?;
    Ok(Some(link.to_owned()))
}

pub(crate) fn write_saved_link(path: &Path, link: &RemoteLink) -> Result<()> {
    if let Some(metadata) = directory_metadata(path)? {
        ensure!(
            metadata.is_file() && !is_reparse(&metadata),
            "拒绝链接或非普通 ZCode 官方链接配置"
        );
    }
    replace(path, &serde_json::to_vec(&json!({"link":link.url}))?)
}

fn configured_data_directory(bytes: &[u8]) -> Result<Option<PathBuf>> {
    let value: Value = serde_json::from_slice(bytes).context("旧桌面设置 JSON 无效")?;
    let object = value.as_object().context("旧桌面设置必须是 JSON 对象")?;
    if let Some(discovered) = object.get("discovered") {
        let discovered = discovered.as_object().context("旧桌面发现设置无效")?;
        if let Some(zcode) = discovered.get("zcode") {
            let zcode = zcode.as_object().context("旧桌面 ZCode 设置无效")?;
            if let Some(path) = zcode.get("dataDirectory") {
                return Ok(Some(parse_data_directory(path)?));
            }
        }
    }
    if let Some(zcode) = object.get("zcodePrototype") {
        let zcode = zcode.as_object().context("旧桌面 ZCode 原型设置无效")?;
        if let Some(path) = zcode.get("dataDirectory") {
            return Ok(Some(parse_data_directory(path)?));
        }
    }
    Ok(None)
}

fn parse_data_directory(value: &Value) -> Result<PathBuf> {
    let raw = value.as_str().context("ZCode 资料目录必须是文本路径")?;
    ensure!(
        !raw.is_empty() && raw.trim() == raw && !raw.chars().any(char::is_control),
        "ZCode 资料目录路径无效"
    );
    let path = PathBuf::from(raw);
    ensure!(path.is_absolute(), "ZCode 资料目录必须是绝对路径");
    ensure!(
        !raw.split(['/', '\\'])
            .any(|component| matches!(component, "." | "..")),
        "ZCode 资料目录路径必须规范化"
    );
    #[cfg(windows)]
    {
        let lowered = raw.to_ascii_lowercase();
        ensure!(
            !raw.starts_with("\\\\")
                && !raw.starts_with("//")
                && !lowered.starts_with(r"\\?\")
                && !lowered.starts_with(r"\\.\"),
            "ZCode 资料目录不支持 UNC 或设备路径"
        );
    }
    Ok(path)
}

fn trusted_directory(path: &Path, label: &str) -> Result<LocalDirectoryIdentity> {
    ensure!(path.is_absolute(), "{label}必须是绝对路径");
    let raw = path
        .to_str()
        .with_context(|| format!("{label}路径不是 UTF-8"))?;
    ensure!(
        !raw.split(['/', '\\'])
            .any(|component| matches!(component, "." | "..")),
        "{label}路径必须规范化"
    );
    let metadata = fs::symlink_metadata(path).with_context(|| format!("无法读取{label}"))?;
    ensure!(
        metadata.is_dir() && !is_reparse(&metadata),
        "拒绝链接或非普通{label}"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        ensure!(
            metadata.uid() == effective_uid() && metadata.mode() & 0o077 == 0,
            "{label}必须由当前用户私有拥有"
        );
    }
    #[cfg(windows)]
    let identity = windows_directory_identity(path).with_context(|| format!("无法核验{label}"))?;
    #[cfg(not(windows))]
    let identity = inspect_local_directory(path).with_context(|| format!("无法核验{label}"))?;
    ensure!(
        Path::new(&identity.canonical_path).is_absolute() && !identity.object_id.is_empty(),
        "{label}身份路径无效"
    );
    Ok(identity)
}

fn valid_mid(value: &str) -> bool {
    !value.is_empty()
        && value.trim() == value
        && value.len() <= MAX_DEVICE_MID_BYTES
        && !value.chars().any(char::is_control)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn fixture() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let root = tempfile::tempdir().unwrap();
        let legacy = root.path().join("legacy");
        let zcode = root.path().join("zcode");
        fs::create_dir_all(legacy.join("desktop-sessions")).unwrap();
        fs::create_dir_all(&zcode).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            for path in [
                legacy.as_path(),
                &legacy.join("desktop-sessions"),
                zcode.as_path(),
            ] {
                fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
            }
        }
        (root, legacy, zcode)
    }

    fn write_settings(legacy: &Path, zcode: &Path, discovered: bool) {
        let value = if discovered {
            serde_json::json!({"discovered":{"zcode":{"dataDirectory":zcode}}})
        } else {
            serde_json::json!({"zcodePrototype":{"dataDirectory":zcode}})
        };
        fs::write(
            legacy.join("desktop-sessions/settings.json"),
            serde_json::to_vec(&value).unwrap(),
        )
        .unwrap();
    }

    #[cfg(windows)]
    fn write_settings_with_application(legacy: &Path, zcode: &Path, application: &Path) {
        let value = serde_json::json!({
            "discovered":{"zcode":{"application":application,"dataDirectory":zcode}}
        });
        fs::write(
            legacy.join("desktop-sessions/settings.json"),
            serde_json::to_vec(&value).unwrap(),
        )
        .unwrap();
    }

    #[test]
    fn configured_application_reader_uses_only_the_registered_zcode_path() {
        let root = tempfile::tempdir().unwrap();
        let application = root.path().join("Program Files/ZCode/ZCode.exe");
        let path = configured_application(&json!({
            "discovered":{"zcode":{"application":application}}
        }))
        .unwrap();
        assert_eq!(path, Some(application));
        assert!(
            configured_application(&json!({"zcodePrototype":{"dataDirectory":"C:\\zcode"}}))
                .unwrap()
                .is_none()
        );
    }

    #[cfg(windows)]
    #[test]
    fn installed_application_reader_verifies_registered_zcode_bundle_without_starting_it() {
        let (_root, legacy, zcode) = fixture();
        let application = legacy.join("portable/ZCode.exe");
        fs::create_dir_all(application.parent().unwrap()).unwrap();
        fs::create_dir_all(application.parent().unwrap().join("resources")).unwrap();
        fs::write(&application, b"synthetic executable fixture").unwrap();
        fs::write(
            application.parent().unwrap().join("resources/app.asar"),
            b"fixture",
        )
        .unwrap();
        write_settings_with_application(&legacy, &zcode, &application);

        let expected = PathBuf::from(
            windows_directory_identity(application.parent().unwrap())
                .unwrap()
                .canonical_path,
        )
        .join("ZCode.exe");
        let bytes = read_legacy_desktop_settings(Some(&legacy))
            .unwrap()
            .unwrap();
        let settings = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(read_saved_application(&settings).unwrap(), Some(expected));
    }

    #[test]
    fn reads_only_a_verified_local_mid_and_preserves_precedence() {
        let (root, legacy, zcode) = fixture();
        write_settings(&legacy, &zcode, true);
        fs::write(
            zcode.join("telemetry-state.json"),
            br#"{"deviceMid":"machine-one","token":"not-read"}"#,
        )
        .unwrap();
        assert_eq!(
            read_local_mid(Some(&legacy), &root.path().join("home"))
                .unwrap()
                .as_deref(),
            Some("machine-one")
        );
    }

    #[test]
    fn refuses_telemetry_from_a_replaced_parent_directory() {
        let temp = tempfile::tempdir().unwrap();
        let data = temp.path().join("data");
        let replacement = temp.path().join("replacement");
        fs::create_dir(&data).unwrap();
        fs::create_dir(&replacement).unwrap();
        fs::write(
            data.join("telemetry-state.json"),
            br#"{"deviceMid":"before"}"#,
        )
        .unwrap();
        fs::write(
            replacement.join("telemetry-state.json"),
            br#"{"deviceMid":"after"}"#,
        )
        .unwrap();
        let expected_parent = inspect_local_directory(&data).unwrap();
        let previous = temp.path().join("previous");
        fs::rename(&data, &previous).unwrap();
        fs::rename(&replacement, &data).unwrap();

        assert!(
            read_verified_file(
                &data.join("telemetry-state.json"),
                Some(&expected_parent),
                MAX_TELEMETRY_BYTES,
                "ZCode telemetry 状态"
            )
            .is_err()
        );
    }

    #[test]
    fn rejects_dot_components_in_selected_data_directory_text() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join(".").join("zcode");
        let value = serde_json::json!(path.to_string_lossy().into_owned());
        assert!(parse_data_directory(&value).is_err());
    }

    #[test]
    fn falls_back_to_the_user_zcode_directory_only_when_legacy_has_no_selection() {
        let (root, legacy, _zcode) = fixture();
        let home = root.path().join("home");
        let fallback = home.join(".zcode/v2");
        fs::create_dir_all(&fallback).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&home, fs::Permissions::from_mode(0o700)).unwrap();
            fs::set_permissions(home.join(".zcode"), fs::Permissions::from_mode(0o700)).unwrap();
            fs::set_permissions(&fallback, fs::Permissions::from_mode(0o700)).unwrap();
        }
        fs::write(
            fallback.join("telemetry-state.json"),
            br#"{"deviceMid":"fallback-mid"}"#,
        )
        .unwrap();
        fs::create_dir_all(legacy.join("desktop-sessions")).unwrap();
        fs::write(legacy.join("desktop-sessions/settings.json"), b"{}").unwrap();
        assert_eq!(
            read_local_mid(Some(&legacy), &home).unwrap().as_deref(),
            Some("fallback-mid")
        );
    }

    #[test]
    fn rejects_malformed_or_unsafe_telemetry() {
        let (_root, legacy, zcode) = fixture();
        write_settings(&legacy, &zcode, true);
        for contents in [
            br#"{"deviceMid":" machine"}"#.as_slice(),
            br#"{"deviceMid":""}"#.as_slice(),
            br#"{"deviceMid":42}"#.as_slice(),
            b"not-json".as_slice(),
        ] {
            fs::write(zcode.join("telemetry-state.json"), contents).unwrap();
            assert!(read_local_mid(Some(&legacy), &std::env::temp_dir().join("home")).is_err());
        }
    }

    #[cfg(unix)]
    #[test]
    fn rejects_linked_directories_and_files() {
        use std::os::unix::fs::symlink;
        let (_root, legacy, zcode) = fixture();
        write_settings(&legacy, &zcode, true);
        let actual = zcode.join("telemetry-state.json");
        let outside = legacy.join("outside.json");
        fs::write(&outside, br#"{"deviceMid":"outside"}"#).unwrap();
        symlink(&outside, &actual).unwrap();
        assert!(read_local_mid(Some(&legacy), &std::env::temp_dir().join("home")).is_err());
    }
}
