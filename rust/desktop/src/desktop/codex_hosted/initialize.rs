//! Explicit cold launch; uncertainty never schedules another App launch.
use super::*;
use crate::{client_inventory::paths, client_profiles::ClientProfiles};
use bridge_codex::hosted::windows::{
    HostedComponent, prepare_ordinary, register_ordinary, verify_ordinary_stopped,
};
use bridge_platform::{CodexDesktopApplication, CodexDesktopLifecycle};
use bridge_storage::{CodexLaunchReservation, Journal};
use sha2::{Digest, Sha256};
use std::{path::PathBuf, process::Child, time::Duration};
use tokio::time::{Instant, sleep};
use uuid::Uuid;

const UNKNOWN: &str = "上次 Codex 启动结果待核验，不能重复启动，请核对原 App 后刷新";
pub(in crate::desktop) mod quit;

#[derive(Deserialize)]
#[serde(
    tag = "action",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
enum Request {
    InitializeDesktopRuntime {
        #[serde(default = "desktop_entry")]
        entry: String,
        request_id: String,
        confirmed: bool,
        tasks_confirmed: bool,
        #[serde(default)]
        quit_confirmation: Option<String>,
        #[serde(default)]
        acknowledge_unavailable: Option<bool>,
    },
}

fn request(value: Value) -> Result<(Uuid, Option<Uuid>)> {
    let Request::InitializeDesktopRuntime {
        entry,
        request_id,
        confirmed,
        tasks_confirmed,
        quit_confirmation,
        acknowledge_unavailable,
    } = serde_json::from_value(value).context("初始化本机 Codex 请求无效")?;
    ensure!(
        entry == "desktop" && confirmed && tasks_confirmed,
        "请确认所有桌面任务已结束，并初始化本机 Codex 连接"
    );
    let id = Uuid::parse_str(&request_id).context("初始化请求标识无效")?;
    ensure!(
        !id.is_nil() && id.to_string() == request_id,
        "初始化请求标识无效"
    );
    let confirmation = quit_confirmation
        .map(|value| -> Result<Uuid> {
            let token = Uuid::parse_str(&value)?;
            ensure!(
                !token.is_nil() && token.to_string() == value,
                "退出确认无效"
            );
            Ok(token)
        })
        .transpose()?;
    ensure!(
        (confirmation.is_some() && acknowledge_unavailable == Some(true))
            || (confirmation.is_none() && acknowledge_unavailable.is_none()),
        "请使用本次签发的退出确认"
    );
    Ok((id, confirmation))
}

async fn same_writer(
    home: &Path,
    application: &CodexDesktopApplication,
    expected_app: Option<u32>,
) -> Result<bool> {
    let Some(endpoint) = HostedEndpoint::discover(home)? else {
        return Ok(false);
    };
    ensure!(
        endpoint.processes().app.process.image_path.canonicalize()? == application.application()
            && endpoint
                .processes()
                .native
                .process
                .image_path
                .canonicalize()?
                == application.native(),
        "当前连接不属于所选 Codex 桌面程序"
    );
    ensure!(
        expected_app.is_none_or(|pid| endpoint.processes().app.process.pid == pid),
        "当前连接不属于本次启动的 Codex 进程"
    );
    let client = endpoint.connect(Duration::from_secs(5)).await?;
    client.close().await;
    endpoint.verify()?;
    Ok(true)
}

fn require_apps_stopped(
    profiles: &ClientProfiles,
    application: &CodexDesktopApplication,
) -> Result<()> {
    ensure!(
        application.stopped()?,
        "请先正常退出 Codex 桌面应用，再初始化连接"
    );
    let inventory = bridge_platform::client_install_snapshot()?;
    for client in inventory.clients {
        if client.id == bridge_platform::ClientInstallId::Codex {
            for image in client.executables {
                ensure!(
                    bridge_platform::snapshot_processes_for_executable(Path::new(&image))?
                        .is_empty(),
                    "请先正常退出其他 Codex 桌面应用，再初始化连接"
                );
            }
        }
    }
    ensure!(
        paths::codex_application(&profiles.directory, profiles.legacy.as_deref())?
            == application.application(),
        "Codex 程序选择已变化"
    );
    Ok(())
}

struct Initialization<'a> {
    profiles: &'a ClientProfiles,
    receipts: &'a Journal,
    operation: Uuid,
    application: &'a CodexDesktopApplication,
    consumer: &'a Path,
    component: &'a Path,
    component_digest: &'a str,
}

impl Initialization<'_> {
    async fn run(
        self,
        launch: impl FnOnce(&Path) -> Result<Child>,
        check_stopped: impl Fn() -> Result<()>,
    ) -> Result<()> {
        let Self {
            profiles,
            receipts,
            operation,
            application,
            consumer,
            component,
            component_digest,
        } = self;
        let selected = profiles.account_home("desktop")?;
        let home = PathBuf::from(&selected.canonical_path);
        let _lifecycle = CodexDesktopLifecycle::acquire(&home)?;
        let scope = super::super::api_accounts::scope(profiles, "desktop")?;
        let intent: [u8; 32] = Sha256::digest(serde_json::to_vec(&(
            "codex-desktop-launch-v1",
            &selected,
            application.application(),
            application.native(),
            consumer,
            component_digest,
        ))?)
        .into();
        let previous = receipts.codex_launch_receipt(operation, scope, intent)?;
        if matches!(previous, Some(CodexLaunchReservation::Complete)) {
            return Ok(());
        }
        ensure!(
            previous != Some(CodexLaunchReservation::Rejected),
            "该次初始化已结束，请重新确认初始化"
        );
        let pending = receipts.pending_codex_launch(scope)?;
        if let Some((_, pending_intent)) = pending {
            ensure!(pending_intent == intent, UNKNOWN);
        }
        let connected = match same_writer(&home, application, None).await {
            Ok(connected) => connected,
            Err(_) => {
                check_stopped()?;
                ensure!(application.completely_stopped()?, UNKNOWN);
                verify_ordinary_stopped(&home)?;
                false
            }
        };
        if connected {
            if let Some((id, intent)) = pending {
                receipts.resolve_codex_launch(id, scope, intent, true)?;
            }
            register_ordinary(&home)?;
            return Ok(());
        }
        check_stopped()?;
        if let Some((id, intent)) = pending {
            ensure!(application.completely_stopped()?, UNKNOWN);
            verify_ordinary_stopped(&home)?;
            receipts.resolve_codex_launch(id, scope, intent, false)?;
            anyhow::bail!("上次启动未形成连接，已核对原进程退出。请再次确认初始化");
        }
        ensure!(
            !receipts.has_pending_codex_writes()?,
            "请先核对未完成的 Codex 操作"
        );
        ensure!(application.completely_stopped()?, UNKNOWN);
        let adapter = prepare_ordinary(
            &home,
            application.application(),
            application.native(),
            component,
            consumer,
        )?;
        register_ordinary(&home)?;
        _lifecycle.check()?;
        check_stopped()?;
        ensure!(
            profiles.account_home("desktop")? == selected,
            "Codex 资料目录已变化"
        );
        ensure!(
            receipts.reserve_codex_launch(operation, scope, intent)?
                == CodexLaunchReservation::Reserved,
            UNKNOWN
        );
        let mut child = match launch(&adapter) {
            Ok(child) => child,
            Err(error) => {
                receipts.resolve_codex_launch(operation, scope, intent, false)?;
                return Err(error);
            }
        };
        let deadline = Instant::now() + Duration::from_secs(25);
        loop {
            ensure!(
                profiles.account_home("desktop")? == selected,
                "Codex 资料目录已变化；启动结果待核验"
            );
            application.verify()?;
            if same_writer(&home, application, Some(child.id())).await? {
                receipts.resolve_codex_launch(operation, scope, intent, true)?;
                return Ok(());
            }
            if child.try_wait()?.is_some() && application.completely_stopped()? {
                receipts.resolve_codex_launch(operation, scope, intent, false)?;
                anyhow::bail!("Codex 已退出，尚未建立原生连接；请检查原 App 并重新确认初始化");
            }
            ensure!(Instant::now() < deadline, UNKNOWN);
            sleep(Duration::from_millis(100)).await;
        }
    }
}

impl Console {
    pub(in crate::desktop) async fn codex_hosted_initialize(&self, value: Value) -> Result<Value> {
        let (operation, confirmation) = request(value)?;
        let write = self.acquire_write_gate().await;
        ensure!(
            self.native_accounts.pending()?.is_none(),
            "请先核对上次接入切换"
        );
        let profiles = self.local_profiles();
        let receipts = self.receipts.clone();
        let reviews = self.codex_initialization.clone();
        let sessions = self.live_sessions.clone();
        let runtime = tokio::runtime::Handle::current();
        let confirmation = tokio::task::spawn_blocking(move || {
            let _write = write;
            let _profile = profiles.directory.lock()?;
            let consumer = std::env::current_exe()?.canonicalize()?;
            let component = HostedComponent::for_desktop(&consumer)?;
            let selected =
                paths::codex_application(&profiles.directory, profiles.legacy.as_deref())?;
            let application = CodexDesktopApplication::open(&selected)?;
            let home = PathBuf::from(profiles.account_home("desktop")?.canonical_path);
            let initialization = Initialization {
                profiles: &profiles,
                receipts: &receipts,
                operation,
                application: &application,
                consumer: &consumer,
                component: component.path(),
                component_digest: component.digest(),
            };
            if let Some(review) =
                quit::prepare_or_quit(&initialization, confirmation, &reviews, || {
                    runtime.block_on(async {
                        tokio::time::timeout(Duration::from_secs(8), async {
                            let sessions: Vec<_> =
                                sessions.read().await.values().cloned().collect();
                            for live in sessions {
                                let status = live
                                    .live_status()
                                    .await?
                                    .context("已有连接的任务状态无法核验，请先在电脑端检查")?;
                                ensure!(
                                    status.status == "idle"
                                        && status.can_send
                                        && live.pending_approvals().is_empty(),
                                    "有 Codex 任务运行或等待确认，请先结束任务再初始化"
                                );
                            }
                            Ok::<_, anyhow::Error>(())
                        })
                        .await
                        .context("已有连接的任务状态核验超时")?
                    })
                })?
            {
                return Ok::<_, anyhow::Error>(Some(review));
            }
            runtime.block_on(initialization.run(
                |adapter| application.launch(&home, adapter),
                || require_apps_stopped(&profiles, &application),
            ))?;
            Ok(None)
        })
        .await??;
        let mut result = self
            .account_list_snapshot(json!({"action":"list", "entry":"desktop"}))
            .await?;
        if let Some(confirmation) = confirmation {
            result["desktopRuntime"]["initializationConfirmation"] = confirmation;
            result["desktopRuntime"]["preparation"] =
                json!({"state":"waiting","taskStateUnavailable":true});
            result["desktopRuntime"]["statusText"] =
                result["desktopRuntime"]["initializationConfirmation"]["reason"].clone();
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initialize_requires_exact_confirmed_local_intent_and_current_uuid() {
        let valid = json!({"action":"initializeDesktopRuntime", "entry":"desktop","requestId":Uuid::new_v4(), "confirmed":true, "tasksConfirmed":true});
        assert!(request(valid.clone()).is_ok());
        for (key, value) in [
            ("entry", json!("remote")),
            ("entry", json!("codex:0123456789abcdef0123456789abcdef")),
            ("confirmed", json!(false)),
            ("tasksConfirmed", json!(false)),
            ("requestId", json!(Uuid::nil())),
            ("home", json!("C:/other")),
            ("application", json!("C:/Codex.exe")),
            ("endpoint", json!("foreign")),
            ("expectedRevision", json!("other")),
            ("acknowledgeUnavailable", json!(true)),
        ] {
            let mut invalid = valid.clone();
            invalid[key] = value;
            assert!(request(invalid).is_err(), "{key}");
        }
        for key in ["confirmed", "tasksConfirmed", "requestId"] {
            let mut invalid = valid.clone();
            invalid.as_object_mut().unwrap().remove(key);
            assert!(request(invalid).is_err());
        }
        let mut confirmed = valid;
        confirmed["quitConfirmation"] = json!(Uuid::new_v4());
        assert!(request(confirmed.clone()).is_err());
        confirmed["acknowledgeUnavailable"] = json!(true);
        assert!(request(confirmed.clone()).is_ok());
        for value in [json!(Uuid::nil()), json!("wrong"), Value::Null] {
            confirmed["quitConfirmation"] = value;
            assert!(request(confirmed.clone()).is_err());
        }
    }
}

#[cfg(test)]
pub(super) mod native_tests;
