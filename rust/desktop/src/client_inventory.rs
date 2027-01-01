use anyhow::{Context, Result, ensure};
use bridge_platform::ClientInstallId;
use bridge_providers::ClaudeCliStore;
use bridge_storage::Directory;
use serde_json::{Value, json};
use std::path::Path;

#[cfg(windows)]
pub(crate) mod paths;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) mod unix_paths;

pub(super) fn legacy_settings(legacy: Option<&Path>) -> Result<Value> {
    let Some(bytes) = crate::zcode_mid::read_legacy_desktop_settings(legacy)? else {
        return Ok(json!({}));
    };
    let settings: Value = serde_json::from_slice(&bytes).context("旧客户端设置格式无效")?;
    ensure!(
        settings.is_object() && settings.get("enabled").is_none_or(Value::is_object),
        "旧客户端设置格式无效"
    );
    Ok(settings)
}

fn client_row(id: ClientInstallId, name: &str, registered: bool) -> Value {
    let (setup_status, description) = match id {
        ClientInstallId::Codex => ("history-only", "仅支持本机只读查看。"),
        ClientInstallId::Zcode => ("unsupported", "请在管理页配置本机官方远控。"),
        ClientInstallId::Claude | ClientInstallId::Deepseek | ClientInstallId::Antigravity => {
            ("unsupported", "暂不可用。")
        }
    };
    // The original settings panel reserves codex-local and desktop-profile
    // for independent homes. Default clients use their own per-family tabs.
    let mut row = json!({
        "id": id,
        "name": name,
        "kind": "desktop",
        "installed": true,
        "enabled": false,
        "configured": registered,
        "selectable": false,
        "connected": false,
        "running": false,
        "connectionState": "idle",
        "setupStatus": setup_status,
        "description": description,
        "reason": description,
        "capabilities": {"accounts": false, "create": false, "management": false}
    });
    if matches!(id, ClientInstallId::Claude | ClientInstallId::Deepseek) {
        row["capabilities"]["accounts"] = json!(true);
    }
    if id == ClientInstallId::Zcode {
        row["connectionMode"] = json!("official-remote");
        row["connectionModes"] = json!([{
            "id":"official-remote", "label":"官方远控", "configured":true, "available":true
        }]);
    }
    row
}

fn include_claude_cli(clients: &mut Vec<Value>, home: &Path) {
    if !home.is_absolute() || crate::client_profiles::directory_identity(home).is_err() {
        return;
    }
    if let Some(desktop) = clients.iter_mut().find(|row| row["id"] == "claude") {
        desktop["cliAvailable"] = json!(true);
        desktop["localCliAvailable"] = json!(true);
        return;
    }

    // The original Claude page also owns the CLI form. A configuration
    // directory alone is not proof of a Desktop installation or a live CLI.
    clients.push(json!({
        "id":"claude", "kind":"claude-cli", "name":"Claude Code",
        "description":"Claude Code CLI 接入", "accountNotice":"独立管理账号与 API",
        "installed":false, "configured":true, "cliAvailable":true, "localCliAvailable":true,
        "enabled":false, "selectable":false, "connected":false, "running":false,
        "setupStatus":"registered", "connectionState":"idle",
        "capabilities":{"accounts":false, "create":false, "management":false}
    }));
}

pub(super) fn include_antigravity(inventory: &mut Value, home: &Path) {
    let Some(rows) = inventory["clients"].as_array_mut() else {
        return;
    };
    if !bridge_providers::antigravity::Store::new(home).configured() {
        return;
    }
    let row = if let Some(row) = rows.iter_mut().find(|row| row["id"] == "antigravity") {
        row
    } else {
        let mut row = client_row(ClientInstallId::Antigravity, "Antigravity", false);
        row["installed"] = json!(false);
        rows.push(row);
        rows.last_mut().unwrap()
    };
    row["capabilities"]["management"] = json!(true);
    row["capabilities"]["accounts"] = json!(cfg!(any(windows, target_os = "linux")));
    row["capabilities"]["localModelSettings"] = json!(true);
    row["readOnly"] = json!(true);
    row["setupStatus"] = json!("history-only");
    row["description"] = json!("在管理页查看本机聊天和已连接来源的模型。");
    row["reason"] = row["description"].clone();
    row["accountNotice"] = json!("本机历史只读");
}

pub fn snapshot(directory: &Directory, legacy: Option<&Path>) -> Value {
    let snapshot = bridge_platform::client_install_snapshot()
        .unwrap_or_else(|_| bridge_platform::ClientInstallSnapshot::unavailable());
    #[cfg(windows)]
    let snapshot = paths::include_desktop_choices(snapshot, directory, legacy);
    let clients = snapshot
        .clients
        .into_iter()
        .filter(|client| client.installed)
        .map(|client| {
            let mut row = client_row(client.id, client.name, false);
            if row["id"] == "claude"
                && client.executables.iter().any(|image| {
                    bridge_platform::snapshot_processes_for_executable(Path::new(image))
                        .is_ok_and(|processes| !processes.is_empty())
                })
            {
                // Display only. A preview obtains independent, complete evidence.
                row["running"] = json!(true);
                row["canConfirmQuit"] = json!(true);
            }
            row
        })
        .collect::<Vec<_>>();
    #[cfg(windows)]
    let clients = windows::merge_registered(clients, directory, legacy);
    let mut clients = clients;
    include_claude_cli(
        &mut clients,
        ClaudeCliStore::from_environment().profile_dir(),
    );
    let plugin = crate::desktop::dsh::project_client(directory, &mut clients);
    #[cfg(windows)]
    if !clients.iter().any(|row| row["id"] == "deepseek")
        && (bridge_storage::HarnessConfigStore::new(directory)
            .load()
            .is_ok_and(|config| !config.executable.is_empty())
            || bridge_platform::detect_harness_executable().is_some())
    {
        clients.push(json!({
            "id":"deepseek", "kind":"desktop", "name":"DeepSeek Harness",
            "description":"官方 Web", "accountNotice":"官方 Web", "reason":"官方 Web",
            "installed":false, "configured":false, "cliAvailable":true,
            "enabled":false, "selectable":false, "connected":false, "running":false,
            "setupStatus":"registered", "connectionState":"idle",
            "capabilities":{"accounts":false, "create":false, "management":false}
        }));
    }
    let error = match directory.client_profiles(legacy) {
        Ok(entries) => {
            clients.extend(entries.iter().map(crate::client_profiles::client_row));
            ""
        }
        Err(_) => "独立接入配置暂不可用，请在客户端与接入中重新检查",
    };
    #[cfg(windows)]
    let error = crate::wsl_profiles::append_clients(directory, &mut clients)
        .err()
        .unwrap_or(error);
    json!({
        "clients": clients,
        "deepseekPlugin": plugin,
        "instanceError": error,
        "inventoryAvailable": snapshot.available,
        "applicationPathsSupported": cfg!(any(target_os = "linux", target_os = "macos")) || (cfg!(windows) && snapshot.available),
        "gatewayRunning": false,
        "wslSupported": false,
        "wslManagementAvailable": false
    })
}

#[cfg(windows)]
pub use windows::profiles;

#[cfg(windows)]
mod windows {
    use super::*;
    use crate::zcode_mid::read_saved_application;
    use bridge_platform::{
        ClientInstallSnapshot, DefaultApplication, identify_default_application,
    };
    use bridge_storage::ClientApplications;
    use serde::Deserialize;
    use std::path::PathBuf;

    #[derive(Deserialize)]
    #[serde(rename_all = "lowercase")]
    enum Family {
        Antigravity,
        Zcode,
    }

    #[derive(Deserialize)]
    #[serde(tag = "operation", rename_all = "lowercase", deny_unknown_fields)]
    enum Request {
        List {},
        Save {
            family: Family,
            kind: String,
            application: String,
        },
    }

    fn identify(path: &Path) -> Option<DefaultApplication> {
        if !bridge_platform::local_application_path(path) {
            return None;
        }
        identify_default_application(path).map(|(kind, _)| kind)
    }

    fn zcode_registered(current: &ClientApplications, legacy: &Value) -> bool {
        match current.zcode.as_deref() {
            Some(path) => identify(path) == Some(DefaultApplication::Zcode),
            None => read_saved_application(legacy).ok().flatten().is_some(),
        }
    }

    fn antigravity_registered(current: &ClientApplications, legacy: &Value) -> bool {
        use DefaultApplication::*;
        let surfaces = [
            ("app", &current.antigravity_app, AntigravityApp),
            ("ide", &current.antigravity_ide, AntigravityIde),
            ("cli", &current.antigravity_cli, AntigravityCli),
        ];
        for (key, saved, expected) in surfaces {
            let path = saved.as_deref().or_else(|| {
                legacy["antigravityApplications"][key]
                    .as_str()
                    .map(Path::new)
            });
            if path.and_then(identify) == Some(expected) {
                return true;
            }
        }
        let discovered = &legacy["discovered"]["antigravity"];
        [
            &legacy["antigravityApplication"],
            &discovered["application"],
            &discovered["executable"],
        ]
        .into_iter()
        .filter_map(Value::as_str)
        .any(|path| match identify(Path::new(path)) {
            Some(AntigravityApp) => current.antigravity_app.is_none(),
            Some(AntigravityIde) => current.antigravity_ide.is_none(),
            Some(AntigravityCli) => current.antigravity_cli.is_none(),
            _ => false,
        })
    }

    pub(super) fn merge_registered(
        mut rows: Vec<Value>,
        directory: &Directory,
        legacy: Option<&Path>,
    ) -> Vec<Value> {
        let current = directory.client_applications().unwrap_or_default();
        let settings = legacy_settings(legacy).unwrap_or_default();
        for (id, name, registered) in [
            (
                ClientInstallId::Zcode,
                "ZCode",
                zcode_registered(&current, &settings),
            ),
            (
                ClientInstallId::Antigravity,
                "Antigravity",
                antigravity_registered(&current, &settings),
            ),
        ] {
            if !registered {
                continue;
            }
            let row = client_row(id, name, true);
            if let Some(existing) = rows.iter_mut().find(|existing| existing["id"] == row["id"]) {
                *existing = row;
            } else {
                rows.push(row);
            }
        }
        rows
    }

    pub(super) fn enabled(settings: &Value, family: &str) -> bool {
        settings["enabled"]
            .get(family)
            .is_some_and(|enabled| enabled != false)
    }

    fn zcode_blocker(
        current: &ClientApplications,
        settings: &Value,
        busy: bool,
        scan: impl FnOnce() -> std::io::Result<ClientInstallSnapshot>,
    ) -> Option<&'static str> {
        if busy {
            return Some("ZCode 客户端仍有活动连接，请先停用后重试");
        }
        if enabled(settings, "zcode") {
            return Some("请先停用 ZCode 手机接入，再重新选择客户端应用");
        }
        let Ok(snapshot) = scan() else {
            return Some("暂不可用");
        };
        if !snapshot.available {
            return Some("暂不可用");
        }
        let detected = snapshot
            .clients
            .iter()
            .any(|client| client.id == ClientInstallId::Zcode && client.installed);
        (detected || zcode_registered(current, settings))
            .then_some("ZCode 客户端已存在，请使用已有管理入口")
    }

    pub fn profiles(
        directory: &Directory,
        legacy: Option<&Path>,
        mut value: Value,
        zcode_busy: bool,
        scan: impl FnOnce() -> std::io::Result<ClientInstallSnapshot>,
    ) -> Result<Value> {
        let fields = value.as_object_mut().context("客户端登记请求无效")?;
        ensure!(
            fields.remove("action").as_ref().and_then(Value::as_str) == Some("client-profiles"),
            "客户端登记操作无效"
        );
        let request: Request = serde_json::from_value(value).context("客户端保存请求无效")?;
        let Request::Save {
            family,
            kind,
            application,
        } = request
        else {
            let current = directory.client_applications()?;
            let settings = legacy_settings(legacy)?;
            let blocker = zcode_blocker(&current, &settings, zcode_busy, scan);
            let antigravity = !enabled(&settings, "antigravity");
            return Ok(json!({"capabilities": [
                {
                    "family": "zcode", "kind": "default-application",
                    "supported": blocker.is_none(), "reason": blocker.unwrap_or_default()
                },
                {
                    "family": "antigravity", "kind": "default-application",
                    "supported": antigravity,
                    "reason": if antigravity { "" } else { "请先停用 Antigravity 手机接入，再选择客户端程序" }
                }
            ]}));
        };
        ensure!(kind == "default-application", "客户端登记类型无效");
        let path = PathBuf::from(application);
        directory.update_client_applications(|current| {
            let settings = legacy_settings(legacy)?;
            match family {
                Family::Antigravity => {
                    ensure!(
                        !enabled(&settings, "antigravity"),
                        "请先停用 Antigravity 手机接入，再选择客户端程序"
                    );
                    let app = match identify(&path) {
                        Some(
                            app @ (DefaultApplication::AntigravityApp
                            | DefaultApplication::AntigravityIde
                            | DefaultApplication::AntigravityCli),
                        ) => app,
                        _ => anyhow::bail!(
                            "所选路径不是可核验的 Antigravity App、IDE 或官方 agy 程序"
                        ),
                    };
                    paths::check_change(current, legacy, &scan()?, app, None, Some(&path))?;
                }
                Family::Zcode => {
                    if let Some(reason) = zcode_blocker(current, &settings, zcode_busy, scan) {
                        anyhow::bail!(reason);
                    }
                    ensure!(
                        identify(&path) == Some(DefaultApplication::Zcode),
                        "所选路径不是可用的 ZCode 客户端应用"
                    );
                    current.zcode = Some(path);
                }
            };
            Ok(())
        })?;
        let row = match family {
            Family::Antigravity => client_row(ClientInstallId::Antigravity, "Antigravity", true),
            Family::Zcode => client_row(ClientInstallId::Zcode, "ZCode", true),
        };
        Ok(json!({"entry":row["id"], "instance":row}))
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::fs;

        fn scan() -> std::io::Result<ClientInstallSnapshot> {
            Ok(ClientInstallSnapshot {
                available: true,
                clients: vec![],
            })
        }

        #[test]
        fn zcode_rechecks_busy_state_and_new_installs_before_persisting_the_default() -> Result<()>
        {
            let fixture = tempfile::tempdir()?;
            let directory = Directory::open(fixture.path().join("profile"))?;
            let app = fixture.path().join("ZCode.exe");
            let resources = fixture.path().join("resources");
            fs::create_dir(&resources)?;
            fs::write(resources.join("app.asar"), b"fixture")?;
            let versioned =
                PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32/notepad.exe");
            fs::copy(versioned, &app)?;
            let list = json!({"action":"client-profiles","operation":"list"});
            let save = json!({"action":"client-profiles","operation":"save","family":"zcode",
                              "kind":"default-application","application":app});
            let options = profiles(&directory, None, list.clone(), false, scan)?;
            assert_eq!(options["capabilities"][0]["supported"], true);
            assert!(profiles(&directory, None, save.clone(), true, scan).is_err());
            assert!(
                profiles(&directory, None, save.clone(), false, || Ok(
                    ClientInstallSnapshot::unavailable()
                ))
                .is_err()
            );
            let detected = || {
                let mut snapshot = scan()?;
                snapshot
                    .clients
                    .push(bridge_platform::ClientInstallProvider {
                        id: ClientInstallId::Zcode,
                        name: "ZCode",
                        installed: true,
                        executables: vec![],
                    });
                Ok(snapshot)
            };
            assert!(profiles(&directory, None, save.clone(), false, detected).is_err());
            assert!(directory.client_applications()?.zcode.is_none());
            let response = profiles(&directory, None, save.clone(), false, scan)?;
            assert_eq!(response["instance"]["connectionMode"], "official-remote");
            assert_eq!(response["instance"]["connected"], false);
            assert!(!response.to_string().contains("ZCode.exe"));
            assert_eq!(directory.client_applications()?.zcode.as_ref(), Some(&app));
            assert_eq!(
                profiles(&directory, None, list, false, scan)?["capabilities"][0]["supported"],
                false
            );
            assert!(profiles(&directory, None, save, false, scan).is_err());
            assert_eq!(
                merge_registered(vec![], &directory, None),
                vec![response["instance"].clone()]
            );
            fs::remove_file(resources.join("app.asar"))?;
            assert!(merge_registered(vec![], &directory, None).is_empty());
            Ok(())
        }

        #[test]
        fn legacy_registration_is_merged_once_and_a_later_enable_blocks_the_open_form() -> Result<()>
        {
            let fixture = tempfile::tempdir()?;
            let directory = Directory::open(fixture.path().join("profile"))?;
            let legacy = fixture.path().join("legacy");
            let settings = legacy.join("desktop-sessions/settings.json");
            let app = fixture.path().join("Antigravity.exe");
            fs::create_dir_all(settings.parent().unwrap())?;
            fs::create_dir_all(fixture.path().join("resources/app"))?;
            fs::write(&app, b"fixture")?;
            fs::write(
                fixture.path().join("resources/app/product.json"),
                br#"{"applicationName":"antigravity"}"#,
            )?;
            let mut data = json!({"antigravityApplications":{"app":app},"enabled":{"antigravity":false},"unrelated":"private"});
            fs::write(&settings, data.to_string())?;
            let row = client_row(ClientInstallId::Antigravity, "Antigravity", false);
            let merged = merge_registered(vec![row], &directory, Some(&legacy));
            assert_eq!(merged.len(), 1);
            assert_eq!(merged[0]["configured"], true);
            assert!(!merged[0].to_string().contains("private"));
            let list = json!({"action":"client-profiles","operation":"list"});
            let options = profiles(&directory, Some(&legacy), list, false, scan)?;
            assert_eq!(options["capabilities"][1]["supported"], true);
            data["enabled"]["antigravity"] = json!(true);
            fs::write(&settings, data.to_string())?;
            let save = json!({"action":"client-profiles","operation":"save","family":"antigravity",
                              "kind":"default-application","application":app});
            assert!(profiles(&directory, Some(&legacy), save, false, scan).is_err());
            assert!(directory.client_applications()?.antigravity_app.is_none());
            assert_eq!(fs::read_to_string(settings)?, data.to_string());
            Ok(())
        }
    }
}
