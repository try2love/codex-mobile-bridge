//! The desktop's program chooser edits installation preferences only. The CLI,
//! independent profiles and remote hosts keep their own runtime identities.
use super::{legacy_settings, windows::enabled};
use anyhow::{Context, Result, bail, ensure};
use bridge_platform::{
    ClientInstallId, ClientInstallSnapshot, DefaultApplication as App,
    identify_default_application, local_application_path, snapshot_processes_for_executable,
};
use bridge_storage::{ClientApplications, Directory, read_legacy_codex_application};
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

#[derive(Deserialize)]
#[serde(tag = "operation", rename_all = "kebab-case", deny_unknown_fields)]
enum Request {
    Applications {},
    ScanCodex {
        previous: String,
    },
    SetApplication {
        family: String,
        surface: String,
        previous: String,
        application: Value,
    },
}

// One entry per row in the original desktop dialog. A family may expose more
// than one program, but only the corresponding slot can be changed.
const PROGRAMS: [(App, &str, &str, &str); 7] = [
    (App::Codex, "codex", "", "Codex"),
    (App::Claude, "claude", "", "Claude Desktop"),
    (App::Deepseek, "deepseek", "", "DeepSeek Harness"),
    (App::Zcode, "zcode", "", "ZCode"),
    (App::AntigravityApp, "antigravity", "app", "Antigravity App"),
    (App::AntigravityIde, "antigravity", "ide", "Antigravity IDE"),
    (App::AntigravityCli, "antigravity", "cli", "Antigravity CLI"),
];

fn slot(current: &mut ClientApplications, app: App) -> &mut Option<PathBuf> {
    match app {
        App::Codex => &mut current.codex,
        App::Claude => &mut current.claude,
        App::Deepseek => &mut current.deepseek,
        App::Zcode => &mut current.zcode,
        App::AntigravityApp => &mut current.antigravity_app,
        App::AntigravityIde => &mut current.antigravity_ide,
        App::AntigravityCli => &mut current.antigravity_cli,
    }
}

fn validated(app: App, path: &Path) -> Option<PathBuf> {
    let (actual, canonical) = identify_default_application(path)?;
    (actual == app).then_some(canonical)
}

fn display_path(path: &Path) -> &str {
    let raw = path.to_str().unwrap_or_default();
    raw.strip_prefix(r"\\?\").unwrap_or(raw)
}

struct Choices<'a> {
    legacy: Option<&'a Path>,
    settings: Value,
}

pub(crate) fn codex_application(directory: &Directory, legacy: Option<&Path>) -> Result<PathBuf> {
    let choices = Choices::read(legacy)?;
    let mut current = directory.client_applications()?;
    let saved = choices.saved(&mut current, App::Codex)?;
    if !saved.as_os_str().is_empty() {
        return validated(App::Codex, &saved).context("原路径已不可用，请重新选择或恢复自动识别。");
    }
    let snapshot = bridge_platform::client_install_snapshot()?;
    let mut candidates = detected(&snapshot, App::Codex)
        .filter_map(|path| validated(App::Codex, path))
        .collect::<Vec<_>>();
    candidates.sort();
    candidates.dedup();
    ensure!(
        candidates.len() == 1,
        "请先在程序路径设置中选择唯一的 Codex 桌面应用"
    );
    Ok(candidates.remove(0))
}

impl<'a> Choices<'a> {
    fn read(legacy: Option<&'a Path>) -> Result<Self> {
        Ok(Self {
            legacy,
            settings: legacy_settings(legacy)?,
        })
    }

    fn saved(&self, current: &mut ClientApplications, app: App) -> Result<PathBuf> {
        if let Some(path) = slot(current, app) {
            return Ok(path.clone());
        }
        if app == App::Codex {
            let Some(legacy) = self.legacy else {
                return Ok(PathBuf::new());
            };
            return Ok(read_legacy_codex_application(&legacy.join("accounts"))?
                .map(PathBuf::from)
                .unwrap_or_default());
        }
        let (_, family, surface, _) = PROGRAMS.iter().find(|row| row.0 == app).unwrap();
        let value = if surface.is_empty() {
            &self.settings[format!("{family}Application")]
        } else if let Some(pin) = self.settings["antigravityApplications"].get(*surface) {
            pin
        } else {
            let old = &self.settings["antigravityApplication"];
            if !old
                .as_str()
                .is_some_and(|path| validated(app, Path::new(path)).is_some())
            {
                return Ok(PathBuf::new());
            }
            old
        };
        match value {
            Value::Null => Ok(PathBuf::new()),
            Value::String(path) => Ok(path.into()),
            _ => bail!("旧客户端程序路径无效"),
        }
    }
}

// The ordinary client list discloses presence and status, never the pinned path.
// A stale manual choice must not silently select another copy during a scan.
pub(super) fn include_desktop_choices(
    mut snapshot: ClientInstallSnapshot,
    directory: &Directory,
    legacy: Option<&Path>,
) -> ClientInstallSnapshot {
    let (Ok(mut current), Ok(choices)) = (directory.client_applications(), Choices::read(legacy))
    else {
        return snapshot;
    };
    for client in &mut snapshot.clients {
        let app = match client.id {
            ClientInstallId::Codex => App::Codex,
            ClientInstallId::Claude => App::Claude,
            ClientInstallId::Deepseek => App::Deepseek,
            _ => continue,
        };
        let Ok(pin) = choices.saved(&mut current, app) else {
            continue;
        };
        if !pin.as_os_str().is_empty() {
            let selected = validated(app, &pin);
            client.installed = selected.is_some();
            client.executables = selected
                .into_iter()
                .map(|path| path.to_string_lossy().into_owned())
                .collect();
        }
    }
    snapshot
}

// Account changes and quit confirmation must still check every detected image.
// A specific selection also constrains which running instance may be controlled.
pub(crate) fn native_selection(
    directory: &Directory,
    legacy: Option<&Path>,
    installed: &mut bridge_platform::ClientInstallProvider,
) -> Result<Option<PathBuf>> {
    let (app, family) = match installed.id {
        ClientInstallId::Claude => (App::Claude, "claude"),
        ClientInstallId::Deepseek => (App::Deepseek, "deepseek"),
        _ => bail!("无效的桌面程序"),
    };
    let mut current = directory.client_applications()?;
    let choices = Choices::read(legacy)?;
    let saved = choices.saved(&mut current, app)?;
    if !saved.as_os_str().is_empty() {
        let selected =
            validated(app, &saved).context("原路径已不可用，请重新选择或恢复自动识别。")?;
        installed
            .executables
            .push(selected.to_string_lossy().into_owned());
        installed.executables.sort();
        installed.executables.dedup();
        return Ok(Some(selected));
    }
    if slot(&mut current, app).is_some() {
        return Ok(None);
    }
    let old = &choices.settings["discovered"][family]["executable"];
    if old.is_null() || old == "" {
        return Ok(None);
    }
    let path = Path::new(old.as_str().context("客户端安装位置已变化")?);
    ensure!(path.is_absolute(), "客户端安装位置已变化");
    let canonical = path.canonicalize()?;
    ensure!(
        installed
            .executables
            .iter()
            .any(|exe| canonical == Path::new(exe)),
        "客户端安装位置已变化"
    );
    Ok(Some(canonical))
}

fn matches_provider(app: App, id: &ClientInstallId) -> bool {
    matches!(
        (app, id),
        (App::Codex, ClientInstallId::Codex)
            | (App::Claude, ClientInstallId::Claude)
            | (App::Deepseek, ClientInstallId::Deepseek)
            | (App::Zcode, ClientInstallId::Zcode)
            | (
                App::AntigravityApp | App::AntigravityIde | App::AntigravityCli,
                ClientInstallId::Antigravity
            )
    )
}

fn detected(snapshot: &ClientInstallSnapshot, app: App) -> impl Iterator<Item = &Path> {
    snapshot
        .clients
        .iter()
        .filter(move |client| client.installed && matches_provider(app, &client.id))
        .flat_map(|client| &client.executables)
        .map(Path::new)
        .filter(move |path| {
            !matches!(
                app,
                App::AntigravityApp | App::AntigravityIde | App::AntigravityCli
            ) || validated(app, path).is_some()
        })
}

fn list(
    directory: &Directory,
    legacy: Option<&Path>,
    snapshot: ClientInstallSnapshot,
) -> Result<Value> {
    let choices = Choices::read(legacy)?;
    let mut current = directory.client_applications()?;
    let mut rows = Vec::new();
    for (app, family, surface, name) in PROGRAMS {
        let saved = choices.saved(&mut current, app)?;
        let manual = !saved.as_os_str().is_empty();
        let selected = if manual {
            validated(app, &saved)
        } else {
            detected(&snapshot, app).next().map(Path::to_owned)
        };
        rows.push(json!({"family":family, "surface":surface, "name":name,
            "application":saved, "missing":manual && selected.is_none(),
            "detected":selected.as_deref().map(display_path).unwrap_or_default()}));
    }
    Ok(json!({"applications":rows}))
}

fn require_stopped(path: &Path, next: Option<&Path>) -> Result<()> {
    if path.as_os_str().is_empty() {
        return Ok(());
    }
    let ordinary = Path::new(display_path(path));
    ensure!(local_application_path(ordinary), "原程序路径无效");
    if !ordinary.try_exists()? {
        return Ok(());
    }
    let canonical = ordinary.canonicalize()?;
    if next != Some(canonical.as_path()) {
        ensure!(
            snapshot_processes_for_executable(&canonical)?.is_empty(),
            "原程序仍在运行，请在正常退出后再更换程序路径"
        );
    }
    Ok(())
}

pub(super) fn check_change(
    current: &mut ClientApplications,
    legacy: Option<&Path>,
    snapshot: &ClientInstallSnapshot,
    app: App,
    previous: Option<&str>,
    path: Option<&Path>,
) -> Result<()> {
    let choices = Choices::read(legacy)?;
    let (_, family, surface, name) = PROGRAMS.iter().find(|row| row.0 == app).unwrap();
    ensure!(
        snapshot.available && !enabled(&choices.settings, family),
        "请先停用原客户端接入并重新核对安装"
    );
    let saved = choices.saved(current, app)?;
    ensure!(
        previous.is_none_or(|expected| saved.to_str() == Some(expected)),
        "程序路径已变更，请重新打开后再试"
    );
    let next = path
        .map(|path| {
            ensure!(local_application_path(path), "请填写本机程序的完整路径");
            validated(app, path).with_context(|| format!("无法核验所选程序，请选择已安装的 {name}"))
        })
        .transpose()?;
    if path == Some(saved.as_path()) {
        return Ok(());
    }
    let discovered = &choices.settings["discovered"][*family];
    let old = if surface.is_empty() {
        discovered
    } else {
        &discovered["installations"][*surface]
    };
    if let Some(image) = old["executable"].as_str() {
        require_stopped(Path::new(image), next.as_deref())?;
    }
    require_stopped(&saved, next.as_deref())?;
    for image in detected(snapshot, app) {
        require_stopped(image, next.as_deref())?;
    }
    let latest = Choices::read(legacy)?;
    ensure!(
        latest.settings == choices.settings
            && latest.saved(current, app)? == saved
            && path.and_then(|p| validated(app, p)) == next,
        "程序路径已变更，请重新打开后再试"
    );
    *slot(current, app) = Some(path.map(Path::to_owned).unwrap_or_default());
    Ok(())
}

pub(crate) fn handle(
    directory: &Directory,
    legacy: Option<&Path>,
    mut value: Value,
    zcode_busy: bool,
    scan: impl FnOnce() -> std::io::Result<ClientInstallSnapshot>,
) -> Result<Value> {
    let fields = value.as_object_mut().context("程序路径设置无效")?;
    ensure!(
        fields.remove("action") == Some(json!("client-profiles")),
        "程序路径设置无效"
    );
    match serde_json::from_value(value).context("程序路径设置无效")? {
        Request::Applications {} => list(directory, legacy, scan()?),
        Request::ScanCodex { previous } => {
            // The account page promises an explicit scan. Keep the current pin
            // if there is no verified installation to switch back to.
            directory.update_client_applications(|current| {
                let snapshot = scan()?;
                let detected = detected(&snapshot, App::Codex)
                    .next()
                    .context("未找到 Codex 桌面程序，请选择已安装的应用程序包或可执行文件")?;
                let image = validated(App::Codex, detected)
                    .context("无法核验所选程序，请选择已安装的 Codex")?;
                check_change(
                    current,
                    legacy,
                    &snapshot,
                    App::Codex,
                    Some(&previous),
                    None,
                )?;
                ensure!(
                    validated(App::Codex, detected).as_ref() == Some(&image),
                    "程序路径已变更，请重新打开后再试"
                );
                Ok(())
            })?;
            Ok(json!({"saved":true}))
        }
        Request::SetApplication {
            family,
            surface,
            previous,
            application,
        } => {
            let (app, ..) = PROGRAMS
                .into_iter()
                .find(|row| row.1 == family && row.2 == surface)
                .context("程序路径设置无效")?;
            ensure!(
                app != App::Zcode || !zcode_busy,
                "请先完成登录并断开 ZCode 官方远控"
            );
            let path = match &application {
                Value::Null => None,
                Value::String(path) => Some(Path::new(path)),
                _ => bail!("程序路径设置无效"),
            };
            directory.update_client_applications(|current| {
                check_change(current, legacy, &scan()?, app, Some(&previous), path)
            })?;
            Ok(json!({"saved":true}))
        }
    }
}
