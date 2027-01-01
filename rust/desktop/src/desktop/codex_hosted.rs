//! Runtime control is local to the default Desktop. It grants no account writes.
use super::Console;
use anyhow::{Context, Result, ensure};
use bridge_codex::hosted::windows::{HostedEndpoint, ordinary_status, release_ordinary};
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::Path;

mod initialize;
#[cfg(test)]
pub(super) use initialize::native_tests::Registry;
pub(super) use initialize::quit::Confirmations;

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "camelCase", deny_unknown_fields)]
enum Request {
    ReleaseDesktopRuntime {
        #[serde(default = "desktop_entry")]
        entry: String,
        confirmed: bool,
    },
}

fn desktop_entry() -> String {
    "desktop".into()
}

fn release_request(value: Value) -> Result<()> {
    let Request::ReleaseDesktopRuntime { entry, confirmed } =
        serde_json::from_value(value).context("解除本机 Codex 接管请求无效")?;
    ensure!(
        entry == "desktop" && confirmed,
        "请确认解除默认本机 Codex 桌面 App 接管"
    );
    Ok(())
}

pub(super) fn snapshot(home: &Path) -> Value {
    let status = match ordinary_status(home) {
        Ok(status) => status,
        Err(_) => {
            return json!({
                "supported":true, "localDesktop":true, "canManage":false,
                "initializationSupported":false, "releaseSupported":false,
                "error":"无法核验本机原生连接设置，请检查原配置"
            });
        }
    };
    if !status.configured {
        return json!({
            "supported":true, "localDesktop":true, "canManage":true,
            "configured":false, "initializationSupported":true, "releaseSupported":false,
            "statusText":"请确认桌面任务已结束并初始化 Codex 原生连接。",
            "preparation":{"state":"idle"}, "currentLaunch":{"state":"not-loaded"}
        });
    }
    let loaded =
        !status.disabled && HostedEndpoint::discover(home).is_ok_and(|value| value.is_some());
    json!({
        "supported":true, "localDesktop":true, "canManage":true,
        "configured":true, "disabled":status.disabled,
        "initializationSupported":true, "releaseSupported":status.can_release, "liveRestore":false,
        "statusText":if status.disabled {
            "桌面 App 接管已解除。当前桌面任务继续运行，完全退出并重开 Codex 后恢复普通启动。"
        } else if loaded {
            "本次 Codex 已加载原生连接组件。"
        } else {
            "已保存本机原生连接设置，当前连接尚未就绪。"
        },
        "preparation":{"state":if loaded { "ready" } else if status.disabled { "disabled" } else { "idle" }},
        "currentLaunch":{"state":if loaded { "loaded" } else { "not-loaded" }},
        "launchRegistration":{
            "state":if status.registered { "ready" } else { "unregistered" },
            "error":if status.registered || status.disabled { Value::Null } else { json!("尚未登记普通启动自动接入") }
        }
    })
}

pub(super) fn project(inventory: &mut Value, home: &Path, _directory: &bridge_storage::Directory) {
    let runtime = snapshot(home);
    let Some(rows) = inventory["clients"].as_array_mut() else {
        return;
    };
    let Some(row) = rows.iter_mut().find(|row| row["id"] == "codex") else {
        return;
    };
    let enabled = runtime["launchRegistration"]["state"] == "ready" && runtime["disabled"] != true;
    let loaded = enabled && runtime["currentLaunch"]["state"] == "loaded";
    row["localDesktop"] = json!(true);
    row["enabled"] = json!(enabled);
    row["configured"] = json!(runtime["configured"] == true);
    row["selectable"] = row["installed"].clone();
    row["connected"] = json!(loaded);
    row["running"] = if loaded { json!(true) } else { Value::Null };
    row["connectionState"] = json!(if loaded {
        "connected"
    } else {
        "needs-initialization"
    });
    row["setupStatus"] = json!(if loaded {
        "session-access"
    } else {
        "needs-initialization"
    });
    row["canInitializeDesktop"] = json!(runtime["initializationSupported"] == true && !loaded);
    row["canQuitDesktop"] = json!(false);
    row["capabilities"]["accounts"] = json!(true);
    row["reason"] = runtime["error"]
        .as_str()
        .map_or_else(|| runtime["statusText"].clone(), |error| json!(error));
    row["description"] = row["reason"].clone();
}

impl Console {
    pub(super) async fn codex_hosted_toggle(&self, value: Value) -> Result<Value> {
        let enabled = super::codex_entry_toggle(&value)?;
        let _write = self.acquire_write_gate().await;
        let profiles = self.local_profiles();
        let selected = profiles.account_home("desktop")?;
        tokio::task::spawn_blocking(move || {
            let _write = _write;
            let _profile = profiles.directory.lock()?;
            ensure!(
                profiles.account_home("desktop")? == selected,
                "Codex 资料目录已变化"
            );
            let home = Path::new(&selected.canonical_path);
            if enabled {
                let _lifecycle = bridge_platform::CodexDesktopLifecycle::acquire(home)?;
                let application = crate::client_inventory::paths::codex_application(
                    &profiles.directory,
                    profiles.legacy.as_deref(),
                )?;
                let application = bridge_platform::CodexDesktopApplication::open(&application)?;
                bridge_codex::hosted::windows::verify_ordinary_selection(
                    home,
                    application.application(),
                    application.native(),
                )?;
                bridge_codex::hosted::windows::register_ordinary(home)?;
                _lifecycle.check()?;
            } else {
                release_ordinary(home)?;
            }
            ensure!(
                profiles.account_home("desktop")? == selected,
                "Codex 资料目录已变化"
            );
            Ok::<_, anyhow::Error>(())
        })
        .await??;
        self.client_inventory().await
    }

    pub(super) async fn codex_hosted_release(&self, value: Value) -> Result<Value> {
        release_request(value)?;
        let _write = self.acquire_write_gate().await;
        let profiles = self.local_profiles();
        let selected = profiles.account_home("desktop")?;
        tokio::task::spawn_blocking(move || {
            let _write = _write;
            let _profile = profiles.directory.lock()?;
            ensure!(
                profiles.account_home("desktop")? == selected,
                "Codex 资料目录已变化"
            );
            let home = Path::new(&selected.canonical_path);
            ensure!(
                ordinary_status(home)?.can_release,
                "尚未准备可管理的本机原生连接"
            );
            release_ordinary(home).context("解除本机原生连接未完成，请刷新核对状态")?;
            ensure!(
                profiles.account_home("desktop")? == selected,
                "Codex 资料目录已变化"
            );
            Ok::<_, anyhow::Error>(())
        })
        .await??;
        self.account_list_snapshot(json!({"action":"list","entry":"desktop"}))
            .await
            .context("接管已解除，账号状态读取未完成，请刷新")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_accepts_only_confirmed_default_desktop_without_override_fields() {
        let request = json!({"action":"releaseDesktopRuntime","entry":"desktop","confirmed":true});
        assert!(release_request(request.clone()).is_ok());
        assert!(
            release_request(json!({"action":"releaseDesktopRuntime","confirmed":true})).is_ok()
        );
        for (key, value) in [
            ("entry", json!("codex:0123456789abcdef0123456789abcdef")),
            ("entry", json!("remote")),
            ("confirmed", json!(false)),
            ("confirmed", json!("true")),
            ("home", json!(r"C:\other")),
            ("endpoint", json!("foreign")),
            ("expectedRevision", json!("foreign")),
            ("action", json!("initializeDesktopRuntime")),
        ] {
            let mut invalid = request.clone();
            invalid[key] = value;
            assert!(release_request(invalid).is_err(), "{key}");
        }
        let mut unconfirmed = request;
        unconfirmed.as_object_mut().unwrap().remove("confirmed");
        assert!(release_request(unconfirmed).is_err());
    }

    #[tokio::test]
    async fn missing_runtime_and_foreign_entries_cannot_change_environment() -> Result<()> {
        let root = tempfile::tempdir()?;
        let home = root.path().join("codex");
        std::fs::create_dir(&home)?;
        let directory = bridge_storage::Directory::open(root.path().join("profile"))?;
        let console = Console::new(directory, home.clone())?;
        assert_eq!(snapshot(&home)["initializationSupported"], true);
        let request = json!({"action":"releaseDesktopRuntime","entry":"desktop","confirmed":true});
        assert!(console.action("accounts", request).await.is_err());
        assert!(!home.join("bridge-rust-hosted").exists());
        Ok(())
    }

    #[tokio::test]
    async fn release_without_registration_keeps_foreign_environment_and_native_files() -> Result<()>
    {
        let root = tempfile::tempdir()?;
        let home = root.path().join("codex");
        std::fs::create_dir(&home)?;
        let directory = bridge_storage::Directory::open(root.path().join("profile"))?;
        let console = Console::new(directory, home.clone())?;
        let image = std::env::current_exe()?;
        let source = std::path::PathBuf::from(
            std::env::var_os("SystemRoot").context("missing Windows root")?,
        )
        .join("System32/sort.exe");
        bridge_codex::hosted::windows::prepare_ordinary(&home, &image, &image, &source, &image)?;
        std::fs::write(home.join("config.toml"), b"preserved-config")?;
        std::fs::write(home.join("auth.json"), b"preserved-auth")?;
        let before = bridge_platform::CodexLaunchEnvironment::open()?.capture()?;
        let request = json!({"action":"releaseDesktopRuntime","entry":"desktop","confirmed":true});
        for _ in 0..2 {
            let result = console.action("accounts", request.clone()).await?;
            assert_eq!(result["desktopRuntime"]["disabled"], true);
            assert_eq!(result["readOnlySnapshot"], true);
            assert_eq!(
                bridge_platform::CodexLaunchEnvironment::open()?.capture()?,
                before
            );
        }
        assert_eq!(
            std::fs::read(home.join("config.toml"))?,
            b"preserved-config"
        );
        assert_eq!(std::fs::read(home.join("auth.json"))?, b"preserved-auth");
        Ok(())
    }
}
