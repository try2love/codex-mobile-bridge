//! Ordinary GUI launch keeps the native byte stream and an independently owned registration.
use super::{HostedFiles, HostedRecord, INVALID, PROTOCOL, Settings};
use anyhow::{Context, Result, ensure};
use bridge_platform::{CodexLaunchEnvironment, CodexLaunchValue, LocalDirectoryIdentity};
use serde::{Deserialize, Serialize};
use std::{
    ffi::{OsStr, OsString},
    path::{Path, PathBuf},
};

const CHANGED: &str = "Codex 普通启动登记已变化，请核对原配置";
#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Phase {
    Enabling,
    Enabled,
    Disabling,
    Disabled,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Registration {
    protocol: String,
    home: LocalDirectoryIdentity,
    adapter: PathBuf,
    original: Option<CodexLaunchValue>,
    expected: Option<CodexLaunchValue>,
    prior_owned: Option<CodexLaunchValue>,
    owns_target: bool,
    phase: Phase,
}

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LaunchSnapshot {
    pub configured: bool,
    pub disabled: bool,
    pub registered: bool,
    pub can_release: bool,
}

trait Environment {
    fn capture(&self) -> Result<Option<CodexLaunchValue>>;
    fn replace(
        &self,
        expected: Option<&CodexLaunchValue>,
        replacement: Option<&CodexLaunchValue>,
    ) -> Result<()>;
}
impl Environment for CodexLaunchEnvironment {
    fn capture(&self) -> Result<Option<CodexLaunchValue>> {
        self.capture()
    }
    fn replace(
        &self,
        expected: Option<&CodexLaunchValue>,
        replacement: Option<&CodexLaunchValue>,
    ) -> Result<()> {
        self.replace(expected, replacement)
    }
}

fn settings(files: &HostedFiles) -> Result<Settings> {
    let bytes = files
        .read(HostedRecord::Settings)?
        .context("尚未准备 Rust 普通启动组件")?;
    let settings: Settings = serde_json::from_slice(&bytes).context(INVALID)?;
    ensure!(
        settings.protocol == PROTOCOL && &settings.home == files.home_identity(),
        INVALID
    );
    Ok(settings)
}

fn registration(files: &HostedFiles) -> Result<Option<Registration>> {
    let Some(bytes) = files.read(HostedRecord::Launch)? else {
        return Ok(None);
    };
    let record: Registration = serde_json::from_slice(&bytes).context(CHANGED)?;
    ensure!(
        record.protocol == PROTOCOL && &record.home == files.home_identity(),
        CHANGED
    );
    let root = files
        .record_path(HostedRecord::Settings)
        .parent()
        .context(INVALID)?
        .canonicalize()?;
    let relative = record.adapter.strip_prefix(&root).context(CHANGED)?;
    let parts = relative.components().collect::<Vec<_>>();
    ensure!(
        parts.len() == 3
            && parts[0].as_os_str() == "bin"
            && parts[2].as_os_str() == "bridge-codex-hosted.exe",
        CHANGED
    );
    let digest = parts[1].as_os_str().to_str().context(CHANGED)?;
    ensure!(
        digest.len() == 64
            && digest
                .bytes()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()),
        CHANGED
    );
    Ok(Some(record))
}

fn save(files: &HostedFiles, record: &Registration) -> Result<()> {
    let previous = files.read(HostedRecord::Launch)?;
    files.replace(
        HostedRecord::Launch,
        previous.as_deref(),
        &serde_json::to_vec(record)?,
    )
}

pub(super) fn control_enabled(files: &HostedFiles, settings: &Settings) -> Result<bool> {
    Ok(registration(files)?.is_none_or(|record| {
        record.owns_target && record.phase == Phase::Enabled && record.adapter == settings.adapter
    }))
}

pub(super) fn control_released(files: &HostedFiles) -> Result<bool> {
    Ok(registration(files)?
        .is_some_and(|record| matches!(record.phase, Phase::Disabling | Phase::Disabled)))
}

pub fn prepare_ordinary(
    home: &Path,
    application: &Path,
    native: &Path,
    source_adapter: &Path,
    consumer: &Path,
) -> Result<PathBuf> {
    let _environment = CodexLaunchEnvironment::open()?;
    let files = HostedFiles::open(home, true)?.context(INVALID)?;
    let _writer = files.lock()?;
    let previous = files.read(HostedRecord::Active)?;
    super::require_stopped(previous.as_deref())?;
    let adapter = files.install_adapter(source_adapter)?;
    super::store_settings(&files, application, native, &adapter, consumer)?;
    if let Some(previous) = previous {
        // A verified dead generation must not look like a live endpoint while
        // the new App is starting. Keep the old bytes if preparation fails.
        files.remove_active(&previous)?;
    }
    Ok(adapter)
}

fn enable(
    files: &HostedFiles,
    environment: &dyn Environment,
    inherited: Option<&OsStr>,
) -> Result<()> {
    let _launch = files.lock_launch()?;
    let settings = settings(files)?;
    let _image = files.verify_adapter(&settings.adapter)?;
    let old = registration(files)?;
    if let Some(inherited) = inherited.filter(|value| !value.is_empty()) {
        let inherited = Path::new(inherited)
            .canonicalize()
            .context("已有其他 Codex 启动环境，保留原配置")?;
        ensure!(
            inherited == settings.adapter
                || old
                    .as_ref()
                    .is_some_and(|record| record.adapter == inherited),
            "已有其他 Codex 启动环境，保留原配置"
        );
    }
    let current = environment.capture()?;
    let target = CodexLaunchValue::for_path(&settings.adapter)?;
    if let Some(record) = &old {
        if record.phase == Phase::Enabling {
            ensure!(
                record.adapter == settings.adapter,
                "请先解除上次未完成的普通启动登记"
            );
            if current.as_ref() == Some(&target) {
                let mut committed = record.clone();
                committed.phase = Phase::Enabled;
                return save(files, &committed);
            }
            ensure!(current == record.expected, CHANGED);
        } else if record.phase == Phase::Enabled {
            ensure!(
                current == Some(CodexLaunchValue::for_path(&record.adapter)?),
                CHANGED
            );
            if record.adapter == settings.adapter {
                return Ok(());
            }
        } else {
            ensure!(record.phase == Phase::Disabled, CHANGED);
            if !record.owns_target
                && record
                    .original
                    .as_ref()
                    .is_some_and(|value| !value.is_empty())
            {
                ensure!(
                    current.as_ref().is_none_or(CodexLaunchValue::is_empty),
                    "已有其他 Codex 启动配置，保留原配置"
                );
            } else {
                ensure!(current == record.original, CHANGED);
            }
        }
    } else {
        ensure!(
            current.as_ref().is_none_or(CodexLaunchValue::is_empty),
            "已有其他 Codex 启动配置，保留原配置"
        );
    }
    let mut record = Registration {
        protocol: PROTOCOL.into(),
        home: files.home_identity().clone(),
        adapter: settings.adapter,
        original: old
            .as_ref()
            .filter(|record| record.owns_target)
            .map_or_else(|| current.clone(), |record| record.original.clone()),
        expected: current.clone(),
        prior_owned: match old.as_ref() {
            Some(record) if record.phase == Phase::Enabled => {
                Some(CodexLaunchValue::for_path(&record.adapter)?)
            }
            Some(record) if record.phase == Phase::Enabling => record.prior_owned.clone(),
            _ => None,
        },
        phase: Phase::Enabling,
        owns_target: true,
    };
    save(files, &record)?;
    environment.replace(current.as_ref(), Some(&target))?;
    record.phase = Phase::Enabled;
    save(files, &record)
}

fn disable(files: &HostedFiles, environment: &dyn Environment) -> Result<()> {
    let _launch = files.lock_launch()?;
    let mut record = match registration(files)? {
        Some(record) => record,
        None => {
            let settings = settings(files)?;
            let _image = files.verify_adapter(&settings.adapter)?;
            let mut record = Registration {
                protocol: PROTOCOL.into(),
                home: files.home_identity().clone(),
                adapter: settings.adapter,
                original: None,
                expected: None,
                prior_owned: None,
                owns_target: false,
                phase: Phase::Disabling,
            };
            save(files, &record)?;
            let current = environment.capture()?;
            record.original = current.clone();
            record.expected = current;
            record.phase = Phase::Disabled;
            return save(files, &record);
        }
    };
    if record.phase == Phase::Disabled {
        return Ok(());
    }
    let target = CodexLaunchValue::for_path(&record.adapter)?;
    record.phase = Phase::Disabling;
    save(files, &record)?;
    let current = environment.capture()?;
    let owned = (record.owns_target && current.as_ref() == Some(&target))
        || (record.prior_owned.is_some() && current == record.prior_owned);
    if owned {
        environment.replace(current.as_ref(), record.original.as_ref())?;
    }
    // A foreign value is preserved. The local disabled record still revokes control.
    record.phase = Phase::Disabled;
    save(files, &record)
}

pub fn register_ordinary(home: &Path) -> Result<()> {
    let environment = CodexLaunchEnvironment::open()?;
    let files = HostedFiles::open(home, false)?.context("尚未准备 Rust 普通启动组件")?;
    enable(
        &files,
        &environment,
        std::env::var_os("CODEX_CLI_PATH").as_deref(),
    )
}

pub fn release_ordinary(home: &Path) -> Result<()> {
    let environment = CodexLaunchEnvironment::open()?;
    let Some(files) = HostedFiles::open(home, false)? else {
        return Ok(());
    };
    disable(&files, &environment)
}

/// A stale private record cannot veto explicit cold recovery forever, but every
/// recorded App, utility, adapter and native process generation must be gone.
pub fn verify_ordinary_stopped(home: &Path) -> Result<()> {
    let Some(files) = HostedFiles::open(home, false)? else {
        return Ok(());
    };
    super::require_stopped(files.read(HostedRecord::Active)?.as_deref())
}

pub fn verify_ordinary_selection(home: &Path, application: &Path, native: &Path) -> Result<()> {
    let files = HostedFiles::open(home, false)?.context("尚未准备 Rust 普通启动组件")?;
    let settings = settings(&files)?;
    ensure!(
        settings.application == application.canonicalize()?
            && settings.native == native.canonicalize()?,
        "Codex 程序选择已变化，请重新确认初始化连接"
    );
    files.verify_adapter(&settings.adapter)?;
    Ok(())
}

pub fn ordinary_status(home: &Path) -> Result<LaunchSnapshot> {
    let Some(files) = HostedFiles::open(home, false)? else {
        return Ok(LaunchSnapshot::default());
    };
    let environment = CodexLaunchEnvironment::open()?;
    launch_status(&files, &environment)
}

fn launch_status(files: &HostedFiles, environment: &dyn Environment) -> Result<LaunchSnapshot> {
    let settings = settings(files)?;
    let record = registration(files)?;
    let target = CodexLaunchValue::for_path(&settings.adapter)?;
    Ok(LaunchSnapshot {
        configured: true,
        can_release: record.is_some() || files.verify_adapter(&settings.adapter).is_ok(),
        disabled: record
            .as_ref()
            .is_some_and(|record| matches!(record.phase, Phase::Disabling | Phase::Disabled)),
        registered: record.is_some_and(|record| {
            record.owns_target
                && record.phase == Phase::Enabled
                && record.adapter == settings.adapter
        }) && environment
            .capture()
            .is_ok_and(|value| value.as_ref() == Some(&target)),
    })
}

fn private_home(image: &Path) -> Option<&Path> {
    let generation = image.parent()?;
    let bin = generation.parent()?;
    let root = bin.parent()?;
    (image.file_name()? == "bridge-codex-hosted.exe"
        && bin.file_name()? == "bin"
        && root.file_name()? == "bridge-rust-hosted")
        .then(|| root.parent())
        .flatten()
}

pub async fn run_selected(arguments: Vec<OsString>) -> Result<i32> {
    let image = std::env::current_exe()?.canonicalize()?;
    let Some(home) = private_home(&image) else {
        let home = std::env::var_os("CODEX_HOME")
            .map(PathBuf::from)
            .context("Hosted Desktop 需要明确的 CODEX_HOME")?;
        return super::run(&home, arguments).await;
    };
    let files = HostedFiles::open(home, false)?.context(INVALID)?;
    let settings = settings(&files)?;
    let _image = files.verify_adapter(&image)?;
    ensure!(settings.adapter == image, INVALID);
    let selected_home = std::env::var_os("CODEX_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("USERPROFILE").map(|home| PathBuf::from(home).join(".codex")));
    let same_home = |path: &Path| {
        bridge_platform::inspect_local_directory(path)
            .is_ok_and(|actual| &actual == files.home_identity())
    };
    let admitted_home = selected_home.as_deref().is_some_and(same_home)
        && std::env::var_os("CODEX_SQLITE_HOME").is_none_or(|path| same_home(Path::new(&path)));
    if admitted_home
        && control_enabled(&files, &settings)?
        && super::stdio_arguments(&arguments)
        && super::app_chain(&settings).is_ok()
    {
        return super::run(home, arguments).await;
    }
    let status = tokio::process::Command::new(&settings.native)
        .args(arguments)
        .env("CODEX_CLI_PATH", &settings.native)
        .env_remove("CMB_CODEX_DESKTOP_CONFIGURATION")
        .creation_flags(0x0800_0000)
        .status()
        .await?;
    Ok(status.code().unwrap_or(1))
}
