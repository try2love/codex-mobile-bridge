//! Program choice changes only the Codex GUI installation, never a CLI owner.
use crate::client_profiles::ClientProfiles;
use anyhow::{Context, Result, ensure};
use bridge_platform::codex_hosted_unix::application::Application;
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::PathBuf;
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
pub(crate) fn handle(profiles: &ClientProfiles, mut value: Value) -> Result<Value> {
    let fields = value.as_object_mut().context("程序路径设置无效")?;
    ensure!(
        fields.remove("action").as_ref().and_then(Value::as_str) == Some("client-profiles"),
        "程序路径设置无效"
    );
    let request: Request = serde_json::from_value(value)?;
    let (previous, next) = match request {
        Request::Applications {} => {
            let saved = profiles
                .directory
                .client_applications()?
                .codex
                .unwrap_or_default();
            let selected = Application::discover(Some(&saved));
            return Ok(
                json!({"applications":[{"family":"codex","surface":"","name":"Codex","application":saved,
                "missing":!saved.as_os_str().is_empty() && selected.is_err(),
                "detected":selected.as_ref().ok().map(|a| a.selection().to_string_lossy().into_owned()).unwrap_or_default()}]}),
            );
        }
        Request::ScanCodex { previous } => (
            previous,
            Some(Application::discover(None)?.selection().to_owned()),
        ),
        Request::SetApplication {
            family,
            surface,
            previous,
            application,
        } => {
            ensure!(
                family == "codex" && surface.is_empty(),
                "当前平台仅提供 Codex 桌面程序路径设置"
            );
            let application = match application {
                Value::Null => None,
                Value::String(path) => Some(PathBuf::from(path)),
                _ => anyhow::bail!("程序路径设置无效"),
            };
            let next = application
                .map(|p| Application::open(&p).map(|a| a.selection().to_owned()))
                .transpose()?;
            (previous, next)
        }
    };
    let home = profiles.account_home("desktop")?;
    let home_path = std::path::Path::new(&home.canonical_path);
    let status = bridge_codex::hosted::unix::ordinary_status(home_path)?;
    ensure!(
        !status.configured || status.disabled,
        "请先停用 Codex 桌面接入再更换程序路径"
    );
    bridge_codex::hosted::unix::verify_stopped(home_path)?;
    profiles.directory.update_client_applications(|current| {
        let saved = current.codex.as_deref().unwrap_or(std::path::Path::new(""));
        ensure!(
            saved.to_str() == Some(&previous),
            "程序路径已变化，请重新打开设置"
        );
        if let Ok(original) = Application::discover(Some(saved)) {
            ensure!(original.stopped()?, "请先正常退出原 Codex 桌面应用");
        } else {
            ensure!(
                saved.as_os_str().is_empty() || !saved.try_exists()?,
                "无法核验原 Codex 应用，请先检查原路径"
            );
        }
        if let Some(next) = &next {
            ensure!(
                Application::open(next)?.stopped()?,
                "请先正常退出所选 Codex 桌面应用"
            );
        }
        ensure!(
            profiles.account_home("desktop")? == home,
            "Codex 资料目录已变化"
        );
        current.codex = Some(next.unwrap_or_default());
        Ok(())
    })?;
    Ok(json!({"saved":true}))
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use bridge_storage::Directory;
    use std::{fs, os::unix::fs::PermissionsExt};
    #[test]
    fn program_choice_requires_local_exact_revision_and_never_selects_a_cli() -> Result<()> {
        let temp = tempfile::tempdir_in("/tmp")?;
        let root = temp.path().canonicalize()?;
        let home = root.join("home");
        fs::create_dir(&home)?;
        let profiles = ClientProfiles {
            directory: Directory::open(root.join("profile"))?,
            legacy: None,
            default_home: home,
            wsl_supported: false,
        };
        let app = root.join("codex");
        let resources = root.join("resources");
        fs::create_dir(&resources)?;
        for file in [&app, &resources.join("codex")] {
            fs::copy("/bin/true", file)?;
            fs::set_permissions(file, fs::Permissions::from_mode(0o700))?;
        }
        fs::write(resources.join("app.asar"), b"fixture")?;
        let valid = json!({"action":"client-profiles","operation":"set-application","family":"codex","surface":"","previous":"","application":app});
        for (field, value) in [
            ("family", json!("claude")),
            ("surface", json!("cli")),
            ("previous", json!("stale")),
            ("application", json!("/bin/true")),
            ("application", json!(42)),
            ("endpoint", json!("foreign")),
        ] {
            let mut invalid = valid.clone();
            invalid[field] = value;
            assert!(handle(&profiles, invalid).is_err(), "{field}");
            assert!(profiles.directory.client_applications()?.codex.is_none());
        }
        handle(&profiles, valid.clone())?;
        assert_eq!(
            profiles.directory.client_applications()?.codex.as_deref(),
            Some(app.as_path())
        );
        assert!(handle(&profiles, valid).is_err());
        let listed = handle(
            &profiles,
            json!({"action":"client-profiles","operation":"applications"}),
        )?;
        assert_eq!(listed["applications"][0]["detected"], json!(app));
        Ok(())
    }
}
