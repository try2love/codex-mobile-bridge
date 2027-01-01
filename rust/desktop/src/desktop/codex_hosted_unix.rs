//! Explicit Unix GUI launch uses the original App's one writer and durable receipts.
use super::{ClientProfiles, Console};
use anyhow::{Context, Result, ensure};
use bridge_codex::hosted::unix::{self, HostedComponent, HostedEndpoint};
use bridge_platform::codex_hosted_unix::{application::Application, files::HostedFiles};
use bridge_storage::{CodexLaunchReservation, Directory, Journal};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::time::{Instant, sleep};
use uuid::Uuid;
const UNKNOWN: &str = "上次 Codex 启动结果待核验，不能重复启动，请核对原 App 后刷新";
#[derive(Deserialize)]
#[serde(
    tag = "action",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
enum Request {
    InitializeDesktopRuntime {
        #[serde(default = "desktop")]
        entry: String,
        request_id: String,
        confirmed: bool,
        tasks_confirmed: bool,
    },
    ReleaseDesktopRuntime {
        #[serde(default = "desktop")]
        entry: String,
        confirmed: bool,
    },
}
fn desktop() -> String {
    "desktop".into()
}
fn initialize_request(value: Value) -> Result<Uuid> {
    let Request::InitializeDesktopRuntime {
        entry,
        request_id,
        confirmed,
        tasks_confirmed,
    } = serde_json::from_value(value)?
    else {
        anyhow::bail!("初始化本机 Codex 请求无效");
    };
    let operation = Uuid::parse_str(&request_id)?;
    ensure!(operation.to_string() == request_id, "初始化请求标识无效");
    ensure!(
        entry == "desktop" && confirmed && tasks_confirmed && !operation.is_nil(),
        "请确认所有桌面任务已结束，并初始化本机 Codex 连接"
    );
    Ok(operation)
}
fn selected(directory: &Directory) -> Result<Application> {
    Application::discover(directory.client_applications()?.codex.as_deref())
}
pub(super) fn snapshot(home: &Path) -> Value {
    let status = match unix::ordinary_status(home) {
        Ok(value) => value,
        Err(_) => {
            return json!({"supported":true,"localDesktop":true,"canManage":false,"initializationSupported":false,"releaseSupported":false,"error":"无法核验本机原生连接设置，请检查原配置"});
        }
    };
    let loaded = !status.disabled && HostedEndpoint::discover(home).is_ok_and(|p| p.is_some());
    json!({
        "supported":true,"localDesktop":true,"canManage":true,"configured":status.configured,"disabled":status.disabled,
        "initializationSupported":true,"releaseSupported":status.configured && !status.disabled,"liveRestore":false,
        "statusText":if loaded { "本次 Codex 已加载原生连接组件。" } else if status.disabled { "桌面 App 接管已解除，原 App 通道继续运行。" } else { "请正常退出 Codex，并在此初始化本次原生连接。" },
        "preparation":{"state":if loaded { "ready" } else { "idle" }},
        "currentLaunch":{"state":if loaded { "loaded" } else { "not-loaded" }},
        "launchRegistration":{"state":if status.configured && !status.disabled { "ready" } else { "unregistered" }},
        "launchMode":"explicit"
    })
}
pub(super) fn project(inventory: &mut Value, home: &Path, directory: &Directory) {
    let Ok(application) = selected(directory) else {
        return;
    };
    inventory["inventoryAvailable"] = json!(true);
    let runtime = snapshot(home);
    let Some(rows) = inventory["clients"].as_array_mut() else {
        return;
    };
    if !rows.iter().any(|r| r["id"] == "codex") {
        rows.push(json!({"id":"codex","kind":"desktop","name":"Codex","installed":true,"capabilities":{"accounts":true,"create":false,"management":false}}));
    }
    let row = rows.iter_mut().find(|r| r["id"] == "codex").unwrap();
    let enabled = runtime["configured"] == true && runtime["disabled"] != true;
    let loaded = enabled && runtime["currentLaunch"]["state"] == "loaded";
    row["localDesktop"] = json!(true);
    row["enabled"] = json!(enabled);
    row["configured"] = runtime["configured"].clone();
    row["selectable"] = json!(true);
    row["connected"] = json!(loaded);
    row["running"] = application.stopped().map_or(Value::Null, |s| json!(!s));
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
        .map_or_else(|| runtime["statusText"].clone(), |e| json!(e));
    row["description"] = row["reason"].clone();
}
async fn same_writer(home: &Path, application: &Application, pid: Option<u32>) -> Result<bool> {
    let Some(endpoint) = HostedEndpoint::discover(home)? else {
        return Ok(false);
    };
    ensure!(
        endpoint.processes().app.image_path == application.application()
            && endpoint.processes().native.image_path == application.native()
            && pid.is_none_or(|id| endpoint.processes().app.pid == id),
        "当前连接不属于所选 Codex 桌面进程"
    );
    let client = endpoint.connect(Duration::from_secs(5)).await?;
    client.close().await;
    endpoint.verify()?;
    Ok(true)
}
struct Initialization<'a> {
    profiles: &'a ClientProfiles,
    receipts: &'a Journal,
    operation: Uuid,
    application: &'a Application,
    consumer: &'a Path,
    component: &'a HostedComponent,
}
impl Initialization<'_> {
    async fn run(self) -> Result<()> {
        let selected = self.profiles.account_home("desktop")?;
        let home = PathBuf::from(&selected.canonical_path);
        let files = HostedFiles::open(&home, true)?.context(UNKNOWN)?;
        let _initialization = files.lock_initialization()?;
        let scope = super::api_accounts::scope(self.profiles, "desktop")?;
        let intent: [u8; 32] = Sha256::digest(serde_json::to_vec(&(
            "codex-unix-desktop-launch-v1",
            &selected,
            self.application.application(),
            self.application.native(),
            self.consumer,
            self.component.digest(),
        ))?)
        .into();
        let previous = self
            .receipts
            .codex_launch_receipt(self.operation, scope, intent)?;
        if previous == Some(CodexLaunchReservation::Complete) {
            return Ok(());
        }
        ensure!(
            previous != Some(CodexLaunchReservation::Rejected),
            "该次初始化已结束，请重新确认初始化"
        );
        let pending = self.receipts.pending_codex_launch(scope)?;
        if let Some((_, old)) = pending {
            ensure!(old == intent, UNKNOWN);
        }
        let connected = match same_writer(&home, self.application, None).await {
            Ok(connected) => connected,
            Err(_) => {
                ensure!(self.application.stopped()?, UNKNOWN);
                unix::verify_stopped(&home)?;
                false
            }
        };
        if connected {
            unix::verify_selection(
                &home,
                self.application.application(),
                self.application.native(),
                self.consumer,
            )?;
            if let Some((id, intent)) = pending {
                self.receipts
                    .resolve_codex_launch(id, scope, intent, true)?;
            }
            return Ok(());
        }
        ensure!(
            self.application.stopped()?,
            "请先正常退出 Codex 桌面应用，再初始化连接"
        );
        unix::verify_stopped(&home)?;
        if let Some((id, intent)) = pending {
            self.receipts
                .resolve_codex_launch(id, scope, intent, false)?;
            anyhow::bail!("上次启动未形成连接，已核对原进程退出。请再次确认初始化");
        }
        ensure!(
            !self.receipts.has_pending_codex_writes()?,
            "请先核对未完成的 Codex 操作"
        );
        let adapter = unix::prepare(
            &home,
            self.application.application(),
            self.application.native(),
            self.component.path(),
            self.consumer,
        )?;
        ensure!(
            self.profiles.account_home("desktop")? == selected,
            "Codex 资料目录已变化"
        );
        ensure!(
            self.receipts
                .reserve_codex_launch(self.operation, scope, intent)?
                == CodexLaunchReservation::Reserved,
            UNKNOWN
        );
        let mut child = match self.application.launch(&home, &adapter) {
            Ok(child) => child,
            Err(e) => {
                self.receipts
                    .resolve_codex_launch(self.operation, scope, intent, false)?;
                return Err(e);
            }
        };
        let deadline = Instant::now() + Duration::from_secs(25);
        let mut launched = None;
        loop {
            files.verify()?;
            self.application.verify()?;
            ensure!(self.profiles.account_home("desktop")? == selected, UNKNOWN);
            if child.try_wait()?.is_some()
                && self.application.stopped()?
                && (!self.application.system_launcher() || launched.is_some())
            {
                self.receipts
                    .resolve_codex_launch(self.operation, scope, intent, false)?;
                anyhow::bail!("Codex 已退出，尚未建立原生连接；请检查原 App 并重新确认初始化");
            }
            if launched.is_none() {
                launched = self.application.launched_process(&child)?;
            }
            if let Some(process) = &launched {
                process.verify()?;
                if same_writer(&home, self.application, Some(process.pid)).await? {
                    self.receipts
                        .resolve_codex_launch(self.operation, scope, intent, true)?;
                    return Ok(());
                }
            }
            ensure!(Instant::now() < deadline, UNKNOWN);
            sleep(Duration::from_millis(100)).await;
        }
    }
}
impl Console {
    pub(super) async fn codex_hosted_initialize(&self, value: Value) -> Result<Value> {
        let operation = initialize_request(value)?;
        let write = self.acquire_write_gate().await;
        let profiles = self.local_profiles();
        let receipts = self.receipts.clone();
        let runtime = tokio::runtime::Handle::current();
        tokio::task::spawn_blocking(move || {
            let _write = write;
            let _profile = profiles.directory.lock()?;
            let consumer = std::env::current_exe()?.canonicalize()?;
            let component = HostedComponent::for_desktop(&consumer)?;
            let application = selected(&profiles.directory)?;
            runtime.block_on(
                Initialization {
                    profiles: &profiles,
                    receipts: &receipts,
                    operation,
                    application: &application,
                    consumer: &consumer,
                    component: &component,
                }
                .run(),
            )
        })
        .await??;
        self.account_list_snapshot(json!({"action":"list","entry":"desktop"}))
            .await
    }
    pub(super) async fn codex_hosted_toggle(&self, value: Value) -> Result<Value> {
        let allowed = super::codex_entry_toggle(&value)?;
        self.set_codex_hosted_enabled(allowed).await?;
        self.client_inventory().await
    }
    async fn set_codex_hosted_enabled(&self, allowed: bool) -> Result<()> {
        let write = self.acquire_write_gate().await;
        let profiles = self.local_profiles();
        tokio::task::spawn_blocking(move || {
            let _write = write;
            let _profile = profiles.directory.lock()?;
            let home = profiles.account_home("desktop")?;
            if allowed {
                let application = selected(&profiles.directory)?;
                unix::verify_selection(
                    Path::new(&home.canonical_path),
                    application.application(),
                    application.native(),
                    &std::env::current_exe()?.canonicalize()?,
                )?;
            }
            unix::set_enabled(Path::new(&home.canonical_path), allowed)?;
            ensure!(
                profiles.account_home("desktop")? == home,
                "Codex 资料目录已变化"
            );
            Ok(())
        })
        .await?
    }
    pub(super) async fn codex_hosted_release(&self, value: Value) -> Result<Value> {
        let Request::ReleaseDesktopRuntime { entry, confirmed } = serde_json::from_value(value)?
        else {
            anyhow::bail!("解除本机 Codex 请求无效");
        };
        ensure!(
            entry == "desktop" && confirmed,
            "请确认解除默认本机 Codex 桌面 App 接管"
        );
        self.set_codex_hosted_enabled(false).await?;
        self.account_list_snapshot(json!({"action":"list","entry":"desktop"}))
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn initialization_requires_exact_default_desktop_and_confirmed_canonical_operation() {
        let valid = json!({"action":"initializeDesktopRuntime","entry":"desktop","requestId":Uuid::new_v4(),"confirmed":true,"tasksConfirmed":true});
        assert!(initialize_request(valid.clone()).is_ok());
        for (key, value) in [
            ("entry", json!("remote")),
            ("entry", json!("codex:other")),
            ("confirmed", json!(false)),
            ("tasksConfirmed", json!(false)),
            ("requestId", json!(Uuid::nil())),
            (
                "requestId",
                json!("urn:uuid:3be4c361-932a-4418-8119-95595217df28"),
            ),
            ("home", json!("/tmp/other")),
            ("application", json!("/tmp/codex")),
            ("endpoint", json!("foreign")),
            ("quitConfirmation", json!(Uuid::new_v4())),
        ] {
            let mut invalid = valid.clone();
            invalid[key] = value;
            assert!(initialize_request(invalid).is_err(), "{key}");
        }
        for key in ["requestId", "confirmed", "tasksConfirmed"] {
            let mut invalid = valid.clone();
            invalid.as_object_mut().unwrap().remove(key);
            assert!(initialize_request(invalid).is_err(), "{key}");
        }
    }
}
