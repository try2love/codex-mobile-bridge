use super::matches_folder;
use crate::windows_local::arguments;
pub(super) use crate::windows_local::owned_ports;
use crate::{DefaultApplication, ProcessSnapshot, identify_default_application, process_snapshot};
use anyhow::{Context, Result, ensure};
use std::path::Path;

pub(super) type Owner = ProcessSnapshot;

fn packaged_server(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    if !name.starts_with("language_server") || !name.ends_with(".exe") {
        return false;
    }
    let Some(resources) = path
        .ancestors()
        .find(|item| item.file_name().is_some_and(|n| n == "resources"))
    else {
        return false;
    };
    let Some(root) = resources.parent() else {
        return false;
    };
    [
        "Antigravity.exe",
        "Antigravity IDE.exe",
        "Antigravity-IDE.exe",
    ]
    .into_iter()
    .any(|file| {
        matches!(
            identify_default_application(&root.join(file)),
            Some((
                DefaultApplication::AntigravityApp | DefaultApplication::AntigravityIde,
                _
            ))
        )
    })
}

pub(super) fn owner(pid: u32, folder: &str) -> Result<(Owner, bool)> {
    let process = process_snapshot::process_snapshot_for_pid(pid)?.context("原生进程不可用")?;
    let image = &process.image_path;
    crate::verified_path::directory_identity(image.parent().context("应用目录无效")?)?;
    let cli = matches!(
        identify_default_application(image),
        Some((DefaultApplication::AntigravityCli, _))
    );
    ensure!(cli || packaged_server(image), "原生应用身份无效");
    let args = arguments(process_snapshot::verified_command(&process)?)?;
    ensure!(matches_folder(&args, folder), "原生进程来源不匹配");
    Ok((process, cli))
}
