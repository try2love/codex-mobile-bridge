use crate::{Directory, replace};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::{
    collections::BTreeMap,
    fs::{self, OpenOptions},
    io::{ErrorKind, Read},
    path::{Path, PathBuf},
};

const MAX_BYTES: usize = 64 * 1024;
const MAX_DEPTH: usize = 16;
const MAX_REVISION: u64 = (1 << 53) - 1;
const DESKTOP_FILE: &str = "desktop-appearance.json";
const LANGUAGE_FILE: &str = "language.json";
const APPLICATIONS_FILE: &str = "client-applications.json";
const FILE_TRANSFER: &str = "file-transfer.json";
const RESET_SETTINGS: &str = "account-reset-settings.json";

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ResetWatch {
    pub enabled: bool,
    pub reminder: bool,
    pub since: f64,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ResetSettings {
    pub codex: ResetWatch,
    pub gemini: ResetWatch,
}

#[derive(Clone, Copy, Serialize)]
pub struct FileTransferSettings {
    #[serde(rename = "clickDownloadMiB")]
    click_download_mib: u64,
}

impl FileTransferSettings {
    pub fn parse(value: &Value) -> Result<Self> {
        let click_download_mib = value
            .as_object()
            .filter(|fields| fields.len() == 1)
            .and_then(|fields| fields.get("clickDownloadMiB"))
            .and_then(Value::as_u64)
            .filter(|limit| (1..=1_048_576).contains(limit))
            .context("下载阈值须为 1–1048576 MiB 的整数")?;
        Ok(Self { click_download_mib })
    }

    pub fn click_download_mib(self) -> u64 {
        self.click_download_mib
    }

    pub fn click_limit_bytes(self) -> u64 {
        self.click_download_mib * 1024 * 1024
    }
}

fn read_preferences(path: &Path) -> Result<Option<Vec<u8>>> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    ensure!(
        metadata.is_file() && metadata.len() <= MAX_BYTES as u64,
        "显示设置文件无效"
    );
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let file = options.open(path)?;
    let opened = file.metadata()?;
    ensure!(opened.is_file(), "显示设置文件无效");
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        ensure!(opened.file_attributes() & 0x400 == 0, "拒绝链接显示设置");
    }
    let mut bytes = Vec::new();
    file.take(MAX_BYTES as u64 + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= MAX_BYTES, "显示设置总大小不能超过 64 KiB");
    Ok(Some(bytes))
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum DesktopTheme {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Appearance {
    theme: DesktopTheme,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Language {
    language: String,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ClientApplications {
    // Absent entries inherit the legacy registration. An empty path explicitly
    // selects automatic discovery, even if a legacy registration still exists.
    pub codex: Option<PathBuf>,
    pub claude: Option<PathBuf>,
    pub deepseek: Option<PathBuf>,
    pub zcode: Option<PathBuf>,
    pub antigravity_app: Option<PathBuf>,
    pub antigravity_ide: Option<PathBuf>,
    pub antigravity_cli: Option<PathBuf>,
}

impl Directory {
    pub fn reset_settings(&self) -> Result<ResetSettings> {
        let Some(bytes) = read_preferences(&self.root().join(RESET_SETTINGS))? else {
            return Ok(ResetSettings::default());
        };
        let settings: ResetSettings = serde_json::from_slice(&bytes)?;
        for watch in [settings.codex, settings.gemini] {
            ensure!(
                watch.since >= 0.0 && (!watch.reminder || watch.since > 0.0),
                "重置动态提醒基线无效"
            );
        }
        Ok(settings)
    }

    pub fn save_reset_settings(&self, settings: ResetSettings) -> Result<()> {
        replace(
            &self.root().join(RESET_SETTINGS),
            &serde_json::to_vec(&settings)?,
        )
    }

    pub fn file_transfer_settings(&self) -> Result<FileTransferSettings> {
        let Some(bytes) = read_preferences(&self.root().join(FILE_TRANSFER))? else {
            return Ok(FileTransferSettings {
                click_download_mib: 20,
            });
        };
        FileTransferSettings::parse(&serde_json::from_slice(&bytes)?)
    }

    pub fn save_file_transfer_settings(&self, settings: FileTransferSettings) -> Result<()> {
        replace(
            &self.root().join(FILE_TRANSFER),
            &serde_json::to_vec(&settings)?,
        )
    }

    pub fn client_applications(&self) -> Result<ClientApplications> {
        match read_preferences(&self.root().join(APPLICATIONS_FILE))
            .context("无法读取客户端登记")?
        {
            Some(bytes) => serde_json::from_slice(&bytes).context("客户端登记格式无效"),
            None => Ok(ClientApplications::default()),
        }
    }

    pub fn update_client_applications(
        &self,
        update: impl FnOnce(&mut ClientApplications) -> Result<()>,
    ) -> Result<()> {
        let _guard = self.lock()?;
        let mut applications = self.client_applications()?;
        update(&mut applications)?;
        let bytes = serde_json::to_vec(&applications)?;
        ensure!(bytes.len() <= MAX_BYTES, "客户端登记总大小不能超过 64 KiB");
        replace(&self.root().join(APPLICATIONS_FILE), &bytes)
    }

    pub fn desktop_language(&self) -> Result<String> {
        if self.configured() {
            return Ok(self.read()?.language);
        }
        let pending = read_preferences(&self.root().join(LANGUAGE_FILE))?
            .and_then(|bytes| serde_json::from_slice::<Language>(&bytes).ok());
        Ok(match pending {
            Some(value) if value.language == "en" => value.language,
            _ => "zh-CN".into(),
        })
    }

    pub fn save_desktop_language(&self, language: &str) -> Result<()> {
        ensure!(matches!(language, "zh-CN" | "en"), "不支持的语言");
        let _guard = self.lock()?;
        if self.configured() {
            let mut profile = self.read()?;
            profile.language = language.to_owned();
            return self.save_runtime_profile_with_lock(&profile, &_guard);
        }
        // A fresh desktop can switch language before any password/profile is set.
        let pending = Language {
            language: language.to_owned(),
        };
        replace(
            &self.root().join(LANGUAGE_FILE),
            &serde_json::to_vec(&pending)?,
        )
    }

    pub fn import_desktop_theme(&self, legacy: &Path) -> Result<()> {
        let target = self.root().join(DESKTOP_FILE);
        if target.try_exists()? {
            return Ok(());
        }
        let Some(bytes) = read_preferences(&legacy.join(DESKTOP_FILE))? else {
            return Ok(());
        };
        let appearance = serde_json::from_slice::<Appearance>(&bytes)?;
        let _guard = self.lock()?;
        if !target.try_exists()? {
            replace(&target, &serde_json::to_vec(&appearance)?)?;
        }
        Ok(())
    }

    pub fn desktop_theme(&self) -> DesktopTheme {
        read_preferences(&self.root().join(DESKTOP_FILE))
            .ok()
            .flatten()
            .and_then(|bytes| serde_json::from_slice::<Appearance>(&bytes).ok())
            .map(|settings| settings.theme)
            .unwrap_or_default()
    }

    pub fn save_desktop_theme(&self, theme: DesktopTheme) -> Result<()> {
        let _guard = self.lock()?;
        replace(
            &self.root().join(DESKTOP_FILE),
            &serde_json::to_vec(&Appearance { theme })?,
        )
    }
}

// The original list controls persist one choice per field and client. Never
// persist search terms, conversation identifiers or arbitrary profile names.
fn valid_list_preference(key: &str, fields: &Map<String, Value>) -> bool {
    let Some((field, client)) = key.split_once(':') else {
        return false;
    };
    let Some(choice) = fields.get("value").and_then(Value::as_str) else {
        return false;
    };
    if fields.len() != 1 {
        return false;
    }
    let family = match client.split_once(':') {
        None => client,
        Some((family @ ("codex" | "claude" | "deepseek"), id))
            if id.len() == 32
                && id
                    .bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()) =>
        {
            family
        }
        _ => return false,
    };
    match (field, family) {
        ("list-mode", "codex" | "claude" | "deepseek" | "antigravity" | "zcode") => {
            matches!(choice, "recent" | "project")
        }
        ("list-source", "codex") => matches!(choice, "all" | "desktop" | "cli" | "ide" | "wsl"),
        ("list-source", "claude") => matches!(choice, "all" | "code" | "cowork" | "cli"),
        ("list-source", "antigravity") => matches!(choice, "all" | "app" | "cli" | "ide"),
        _ => false,
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DisplayChange {
    key: String,
    value: Map<String, Value>,
    #[serde(default)]
    if_absent: bool,
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DisplaySnapshot {
    pub revision: u64,
    values: BTreeMap<String, Map<String, Value>>,
}

fn check_depth(value: &Value, depth: usize) -> Result<()> {
    ensure!(depth <= MAX_DEPTH, "显示设置层级过深");
    match value {
        Value::Object(fields) => fields
            .values()
            .try_for_each(|item| check_depth(item, depth + 1)),
        Value::Array(items) => items
            .iter()
            .try_for_each(|item| check_depth(item, depth + 1)),
        _ => Ok(()),
    }
}

impl DisplaySnapshot {
    fn encode(&self) -> Result<Vec<u8>> {
        ensure!(self.revision <= MAX_REVISION, "显示设置版本无效");
        // The values map is depth zero. Each named preferences object is depth one.
        for (key, fields) in &self.values {
            if !matches!(key.as_str(), "appearance" | "composer-preferences") {
                ensure!(valid_list_preference(key, fields), "会话列表设置无效");
            }
            for item in fields.values() {
                check_depth(item, 2)?;
            }
        }
        let mut raw = serde_json::to_vec_pretty(self)?;
        raw.push(b'\n');
        ensure!(raw.len() <= MAX_BYTES, "显示设置总大小不能超过 64 KiB");
        Ok(raw)
    }
}

pub struct DisplayPreferences {
    path: PathBuf,
    current: DisplaySnapshot,
}

#[derive(Debug)]
pub enum DisplayWriteError {
    Invalid(anyhow::Error),
    Save(anyhow::Error),
}

impl DisplayPreferences {
    pub fn open(directory: &Directory) -> Result<Self> {
        let path = directory.root().join("display-preferences.json");
        let current: DisplaySnapshot = match read_preferences(&path)? {
            Some(bytes) => serde_json::from_slice(&bytes).context("显示设置格式无效")?,
            None => DisplaySnapshot::default(),
        };
        current.encode()?;
        Ok(Self { path, current })
    }

    pub fn snapshot(&self) -> &DisplaySnapshot {
        &self.current
    }

    pub fn update(&mut self, change: DisplayChange) -> Result<bool, DisplayWriteError> {
        if change.if_absent && self.current.values.contains_key(&change.key) {
            // An ignored first import still has to be a valid settings document.
            DisplaySnapshot {
                revision: 0,
                values: BTreeMap::from([(change.key, change.value)]),
            }
            .encode()
            .map_err(DisplayWriteError::Invalid)?;
            return Ok(false);
        }
        let mut next = self.current.clone();
        next.values.insert(change.key, change.value);
        next.revision += 1;
        let raw = next.encode().map_err(DisplayWriteError::Invalid)?;
        replace(&self.path, &raw).map_err(DisplayWriteError::Save)?;
        self.current = next;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn file_transfer_policy_is_bounded_persistent_and_distinguishes_invalid_from_missing()
    -> Result<()> {
        let temp = tempfile::tempdir()?;
        let directory = Directory::open(temp.path().join("profile"))?;
        let path = directory.root().join(FILE_TRANSFER);
        assert_eq!(directory.file_transfer_settings()?.click_download_mib(), 20);
        assert!(!path.exists());
        let settings = FileTransferSettings::parse(&json!({"clickDownloadMiB":1048576}))?;
        directory.save_file_transfer_settings(settings)?;
        let reopened = Directory::open(directory.root())?;
        assert_eq!(
            reopened.file_transfer_settings()?.click_limit_bytes(),
            1u64 << 40
        );
        fs::write(&path, "{}")?;
        assert!(directory.file_transfer_settings().is_err());
        #[cfg(unix)]
        {
            fs::remove_file(&path)?;
            let target = temp.path().join("target");
            fs::write(&target, serde_json::to_vec(&settings)?)?;
            std::os::unix::fs::symlink(&target, &path)?;
            assert!(directory.file_transfer_settings().is_err());
            assert!(directory.save_file_transfer_settings(settings).is_err());
        }
        Ok(())
    }

    #[test]
    fn application_registrations_merge_under_lock_and_preserve_invalid_data() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let directory = Directory::open(temp.path().join("profile"))?;
        let path = directory.root().join(APPLICATIONS_FILE);
        assert!(directory.client_applications()?.antigravity_app.is_none());
        assert!(!path.exists());
        let app = temp.path().join("Antigravity.exe");
        directory.update_client_applications(|apps| {
            apps.antigravity_app = Some(app.clone());
            Ok(())
        })?;
        let second = Directory::open(directory.root())?;
        let lock = directory.lock()?;
        assert!(
            second
                .update_client_applications(|_| panic!("competing writer"))
                .is_err()
        );
        drop(lock);
        let cli = temp.path().join("agy.exe");
        second.update_client_applications(|apps| {
            apps.antigravity_cli = Some(cli.clone());
            Ok(())
        })?;
        let loaded = directory.client_applications()?;
        assert_eq!(loaded.antigravity_app, Some(app));
        assert_eq!(loaded.antigravity_cli, Some(cli));
        let previous = fs::read(&path)?;
        assert!(
            directory
                .update_client_applications(|apps| {
                    apps.zcode = Some(PathBuf::from("x".repeat(MAX_BYTES)));
                    Ok(())
                })
                .is_err()
        );
        assert_eq!(fs::read(&path)?, previous);
        fs::write(&path, b"{")?;
        assert!(directory.update_client_applications(|_| Ok(())).is_err());
        assert_eq!(fs::read(&path)?, b"{");
        Ok(())
    }

    #[test]
    fn theme_is_independent_of_browser_settings_and_handles_invalid_values() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let directory = Directory::open(temp.path().join("theme"))?;
        assert_eq!(directory.desktop_theme(), DesktopTheme::System);
        directory.save_desktop_theme(DesktopTheme::Dark)?;
        let reopened = Directory::open(directory.root())?;
        assert_eq!(reopened.desktop_theme(), DesktopTheme::Dark);
        assert!(serde_json::from_value::<DesktopTheme>(json!("unknown")).is_err());
        let guard = directory.lock()?;
        assert!(reopened.save_desktop_theme(DesktopTheme::Light).is_err());
        assert_eq!(directory.desktop_theme(), DesktopTheme::Dark);
        drop(guard);
        assert_eq!(DisplayPreferences::open(&directory)?.snapshot().revision, 0);
        fs::write(directory.root().join(DESKTOP_FILE), b"{")?;
        assert_eq!(directory.desktop_theme(), DesktopTheme::System);
        Ok(())
    }

    #[test]
    fn list_preferences_validate_client_scope_on_import_and_reload() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let dir = Directory::open(temp.path().join("profile"))?;
        let mut store = DisplayPreferences::open(&dir)?;
        let profile = format!("claude:{}", "ab".repeat(16));
        for (key, value) in [
            ("list-source:codex", "wsl"),
            ("list-source:claude", "cli"),
            (&format!("list-source:{profile}"), "cowork"),
            (&format!("list-mode:{profile}"), "project"),
            ("list-source:antigravity", "ide"),
            ("list-mode:deepseek", "recent"),
            ("list-mode:zcode", "project"),
        ] {
            let change = serde_json::from_value(json!({"key":key,"value":{"value":value}}))?;
            assert!(store.update(change).unwrap());
        }
        let saved = fs::read(&store.path)?;
        let mut store = DisplayPreferences::open(&dir)?;
        assert_eq!(store.snapshot().encode()?, saved);
        for (key, value) in [
            ("list-source:claude", json!({"value":"desktop"})),
            ("list-source:deepseek", json!({"value":"all"})),
            ("list-mode:codex:../", json!({"value":"project"})),
            (
                "list-mode:codex:0123456789ABCDEF0123456789ABCDEF",
                json!({"value":"project"}),
            ),
            (
                "list-source:antigravity:0123456789abcdef0123456789abcdef",
                json!({"value":"app"}),
            ),
            ("list-mode:claude", json!({"value":"all"})),
            ("list-mode:zcode", json!({"value":[]})),
            (
                "list-mode:zcode",
                json!({"value":"recent","query":"private"}),
            ),
        ] {
            let change = serde_json::from_value(json!({"key":key,"value":value,"ifAbsent":true}))?;
            assert!(matches!(
                store.update(change),
                Err(DisplayWriteError::Invalid(_))
            ));
        }
        assert_eq!(store.snapshot().encode()?, saved);
        assert_eq!(fs::read(&store.path)?, saved);
        fs::write(
            &store.path,
            br#"{"revision":1,"values":{"list-source:codex":{"value":"cowork"}}}"#,
        )?;
        assert!(DisplayPreferences::open(&dir).is_err());
        Ok(())
    }

    #[test]
    fn display_settings_reject_invalid_or_uncommitted_revisions() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let dir = Directory::open(temp.path().join("profile"))?;
        let mut store = DisplayPreferences::open(&dir)?;
        let change = |text: &str| {
            serde_json::from_value::<DisplayChange>(json!({
                "key":"appearance", "value":{"text":text}
            }))
        };
        assert!(store.update(change(&"x".repeat(40000))?).unwrap());
        let before = fs::read(&store.path)?;
        let oversized = serde_json::from_value(
            json!({"key":"composer-preferences", "value":{"text":"大".repeat(10000)}}),
        )?;
        assert!(store.update(oversized).is_err());
        let mut nested = json!({});
        for _ in 0..16 {
            nested = json!({"next":nested});
        }
        let deep =
            serde_json::from_value(json!({"key":"appearance", "ifAbsent":true,"value":nested}))?;
        assert!(store.update(deep).is_err());
        assert_eq!(fs::read(&store.path)?, before);
        assert_eq!(DisplayPreferences::open(&dir)?.snapshot().revision, 1);
        store.path = dir.root().join("missing/preferences.json");
        assert!(store.update(change("unsaved")?).is_err());
        assert_eq!(store.snapshot().encode()?, before);
        fs::write(
            dir.root().join("display-preferences.json"),
            br#"{"revision":2,"values":{"appearance":[]}}"#,
        )?;
        assert!(DisplayPreferences::open(&dir).is_err());
        Ok(())
    }
}
