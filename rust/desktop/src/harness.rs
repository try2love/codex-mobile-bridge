use anyhow::{Context, Result, ensure};
use bridge_platform::detect_harness_executable;
use bridge_storage::{Directory, HarnessConfig, HarnessConfigStore};
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::Path;

#[cfg(windows)]
pub(crate) mod web;

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "camelCase", deny_unknown_fields)]
enum Request {
    Status { executable: Option<String> },
    Detect {},
    Save(SaveRequest),
}

// The original panel nests the same three fields used by the first Tauri builds.
#[derive(Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum SaveRequest {
    Panel { config: HarnessConfig },
    Flat(HarnessConfig),
}

pub fn action(directory: &Directory, legacy: Option<&Path>, value: Value) -> Result<Value> {
    let request: Request = serde_json::from_value(value).context("Harness 操作请求无效")?;
    let store = HarnessConfigStore::new(directory);
    let _lock = directory.lock()?;
    if let Some(legacy) = legacy {
        store.import_legacy_once(legacy)?;
    }
    let config = store.load()?;
    match request {
        Request::Status { executable } => {
            if let Some(path) = &executable {
                ensure!(
                    !path.trim().is_empty() && !path.chars().any(char::is_control),
                    "Harness 程序路径无效"
                );
            }
            let running = running(&config, executable.as_deref());
            Ok(status(config, running))
        }
        Request::Detect {} => {
            let detected = detect_harness_executable();
            let running = running(&config, detected.as_deref().and_then(Path::to_str));
            let mut response = status(config, running);
            response["detected"] = json!(detected);
            Ok(response)
        }
        Request::Save(SaveRequest::Panel { config: next } | SaveRequest::Flat(next)) => {
            ensure!(
                running(&config, Some(&next.executable)) == Some(false),
                "无法核验 Harness 已停止；暂不允许修改配置"
            );
            let saved = store.save_checked(next, |home| {
                crate::client_profiles::check_default_home(directory, legacy, home)
            })?;
            Ok(status(saved, Some(false)))
        }
    }
}

fn status(config: HarnessConfig, running: Option<bool>) -> Value {
    let state = match running {
        Some(true) => "running",
        Some(false) => "stopped",
        None => "unknown",
    };
    json!({"state":state,"running":running,"config":config,"logs":[]})
}

fn running(config: &HarnessConfig, candidate: Option<&str>) -> Option<bool> {
    let saved = Path::new(&config.executable);
    let executable = match candidate {
        Some(path) => Path::new(path).to_path_buf(),
        None if config.executable.is_empty() => detect_harness_executable()?,
        None => saved.to_path_buf(),
    };
    // Changing the selected file cannot bypass a running instance of the saved one.
    if !config.executable.is_empty()
        && saved != executable
        && saved.try_exists().ok()?
        && process_running(saved)?
    {
        return Some(true);
    }
    process_running(&executable)
}

fn process_running(path: &Path) -> Option<bool> {
    #[cfg(windows)]
    if path.extension()?.eq_ignore_ascii_case("js") {
        return bridge_platform::HarnessProgram::inspect(&path.canonicalize().ok()?)
            .ok()?
            .running()
            .ok();
    }
    // Other scripts cannot identify the host process that runs them.
    if !path.is_absolute() || !path.extension()?.eq_ignore_ascii_case("exe") {
        return None;
    }
    bridge_platform::snapshot_processes_for_executable(&path.canonicalize().ok()?)
        .ok()
        .map(|processes| !processes.is_empty())
}
