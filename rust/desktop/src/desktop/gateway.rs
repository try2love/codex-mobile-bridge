use super::Console;
use anyhow::{Context, Result, ensure};
use bridge_gateway::{AuthDevicesCommand, CloudConnection, Pairing, RunningGateway};
use bridge_storage::Profile;
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    path::Path,
    time::{Duration, Instant},
};
use uuid::Uuid;

#[derive(Default)]
pub(super) struct State {
    pub running: Option<RunningGateway>,
    confirmation: Option<Confirmation>,
    clouds: std::collections::HashMap<String, SavedCloud>,
    web_denied: std::collections::HashSet<String>,
    mobile_denied: std::collections::HashSet<String>,
}
struct SavedCloud {
    generation: u64,
    web_revision: u64,
    web_allowed: bool,
    connection: CloudConnection,
}
struct Confirmation {
    token: Uuid,
    intent: [u8; 32],
    profile: Vec<u8>,
    instance: Uuid,
    expires: Instant,
}
impl State {
    async fn start(&mut self, console: &Console) -> Result<()> {
        if self
            .running
            .as_ref()
            .is_some_and(RunningGateway::is_running)
        {
            return Ok(());
        }
        self.stop().await?;
        let factory = console.remote.gateway_factory();
        self.running = Some(
            RunningGateway::start_with_remote_factories(
                &console.directory,
                factory.clone().map(|value| value as _),
                factory.clone().map(|value| value as _),
                factory.map(|value| value as _),
            )
            .await?,
        );
        // Cloud configuration errors remain visible on the cloud panel and do not
        // prevent the independently authenticated local and LAN listeners.
        let _ = self.cloud_status(console).await;
        Ok(())
    }
    pub async fn stop(&mut self) -> Result<()> {
        self.confirmation = None;
        for (_, cloud) in self.clouds.drain() {
            cloud.connection.close().await;
        }
        if let Some(gateway) = self.running.take() {
            gateway.stop().await?;
        }
        Ok(())
    }
    async fn cloud_status(&mut self, console: &Console) -> Result<Value> {
        let root = console
            .legacy_data_dir
            .as_deref()
            .unwrap_or(console.directory.root())
            .to_owned();
        let source = root.clone();
        let result =
            tokio::task::spawn_blocking(move || bridge_storage::cloud::status(&source)).await?;
        let mut status = match result {
            Ok(status) => status,
            Err(error) => {
                for (_, cloud) in self.clouds.drain() {
                    cloud.connection.close().await;
                }
                return Err(error);
            }
        };
        let rows = status["profiles"]
            .as_array_mut()
            .context("云账号状态无效")?;
        let running = self
            .running
            .as_ref()
            .is_some_and(RunningGateway::is_running);
        let mut retained = std::collections::HashSet::new();
        for row in rows {
            let id = row["profile_id"]
                .as_str()
                .context("云账号身份无效")?
                .to_owned();
            let generation = row["connection_generation"]
                .as_u64()
                .context("云账号代次无效")?;
            if self.web_denied.contains(&id) {
                row["web_access"]["allowed"] = json!(false);
                row["web_access"]["error"] = json!("web_access_storage_error");
            }
            let web_revision = row["web_access"]["revision"].as_u64().unwrap_or_default();
            let web_allowed =
                row["web_access"]["allowed"] == true && row["web_access"]["error"] == "";
            let enabled = running
                && row["enabled"] == true
                && row["credentials_migration_required"] == false
                && !self.mobile_denied.contains(&id);
            if self.mobile_denied.contains(&id) {
                row["runtime"] =
                    json!({"state":"unavailable","code":"device_access_storage_error"});
            }
            let stale = self.clouds.get(&id).is_some_and(|cloud| {
                cloud.generation != generation
                    || cloud.web_revision != web_revision
                    || cloud.web_allowed != web_allowed
                    || !enabled
            });
            if stale && let Some(cloud) = self.clouds.remove(&id) {
                cloud.connection.close().await;
            }
            if enabled && !self.clouds.contains_key(&id) {
                let connection = self.running.as_ref().context("网关已停止")?.cloud_saved(
                    root.clone(),
                    id.clone(),
                    generation,
                    web_revision,
                    web_allowed,
                )?;
                if let Some(app) = console
                    .live_event_app
                    .read()
                    .ok()
                    .and_then(|slot| slot.clone())
                {
                    use tauri::Emitter;
                    let mut updates = connection.updates();
                    tokio::spawn(async move {
                        while updates.changed().await.is_ok() {
                            let event = updates.borrow_and_update().clone();
                            let _ = app.emit("bridge:events", event);
                        }
                    });
                }
                self.clouds.insert(
                    id.clone(),
                    SavedCloud {
                        generation,
                        web_revision,
                        web_allowed,
                        connection,
                    },
                );
            }
            if let Some(cloud) = self.clouds.get(&id) {
                let state = match cloud.connection.state() {
                    "online" => "connected",
                    state => state,
                };
                row["runtime"] = json!({"state":state});
                row["pairing_requests"] = json!(cloud.connection.pairing_requests());
                retained.insert(id);
            }
        }
        let removed = self
            .clouds
            .keys()
            .filter(|id| !retained.contains(*id))
            .cloned()
            .collect::<Vec<_>>();
        for id in removed {
            if let Some(cloud) = self.clouds.remove(&id) {
                cloud.connection.close().await;
            }
        }
        Ok(status)
    }
    fn confirm(&mut self, mut intent: Value, profile: &Profile) -> Result<Option<Value>> {
        let supplied = intent
            .as_object_mut()
            .context("设置请求无效")?
            .remove("confirmation");
        let intent: [u8; 32] = Sha256::digest(serde_json::to_vec(&intent)?).into();
        let Some(gateway) = self.running.as_ref().filter(|gateway| gateway.is_running()) else {
            ensure!(supplied.is_none(), "网关状态已变化，请刷新后重试");
            return Ok(None);
        };
        let bytes = serde_json::to_vec(profile)?;
        let instance = gateway.instance();
        if let Some(supplied) = supplied {
            let expected = self.confirmation.take().context("重启确认已失效，请重试")?;
            ensure!(
                supplied == expected.token.to_string()
                    && expected.intent == intent
                    && expected.profile == bytes
                    && expected.instance == instance
                    && expected.expires > Instant::now(),
                "配置或网关状态已变化，请重新确认"
            );
            return Ok(None);
        }
        let token = Uuid::new_v4();
        self.confirmation = Some(Confirmation {
            token,
            intent,
            profile: bytes,
            instance,
            expires: Instant::now() + Duration::from_secs(120),
        });
        Ok(Some(
            json!({"confirmation":token,"impact":["手机连接","工作台连接"]}),
        ))
    }
}
pub(super) async fn cloud_status(console: &Console) -> Result<Value> {
    console.gateway.lock().await.cloud_status(console).await
}
pub(super) async fn deny_cloud_web(console: &Console, id: &str) {
    let mut state = console.gateway.lock().await;
    state.web_denied.insert(id.to_owned());
    if let Some(cloud) = state.clouds.remove(id) {
        cloud.connection.close().await;
    }
}
pub(super) async fn disconnect_cloud(console: &Console, id: &str) {
    let mut state = console.gateway.lock().await;
    state.mobile_denied.insert(id.to_owned());
    if let Some(cloud) = state.clouds.remove(id) {
        cloud.connection.close().await;
    }
}
pub(super) async fn clear_mobile_denial(console: &Console, id: &str) {
    console.gateway.lock().await.mobile_denied.remove(id);
}
pub(super) async fn clear_cloud_web_denial(console: &Console, id: &str) {
    console.gateway.lock().await.web_denied.remove(id);
}
pub(super) async fn snapshot(console: &Console, value: &mut Value) -> Result<()> {
    let state = console.gateway.lock().await;
    let runtime = state
        .running
        .as_ref()
        .map(RunningGateway::status)
        .unwrap_or_else(|| json!({"running":false}));
    let running = runtime["running"] == true;
    let urls = runtime.get("urls").cloned().unwrap_or_else(|| json!([]));
    value["runtime"] = runtime;
    value["runtime"]["available"] = json!(true);
    value["urls"] = urls.clone();
    value["lanUrls"] = json!(
        urls.as_array()
            .into_iter()
            .flatten()
            .filter(|url| url.as_str().is_some_and(|url| url.starts_with("https://")))
            .cloned()
            .collect::<Vec<_>>()
    );
    value["devicesAvailable"] = json!(running);
    value["networkInterfaces"] = serde_json::to_value(
        bridge_gateway::lan_interfaces()?
            .into_iter()
            .map(|row| json!({"id":row.id,"name":row.name,"addresses":row.addresses}))
            .collect::<Vec<_>>(),
    )?;
    if console.directory.configured() {
        let profile = console.directory.read()?;
        value["preferences"]["localAccess"] = json!(profile.local_access);
        value["preferences"]["lan"] = json!(profile.lan);
        value["preferences"]["lanInterfaces"] = json!(profile.lan_interfaces);
        value["preferences"]["autoStart"] = json!(profile.auto_start);
        value["passwordRevision"] =
            json!(hex::encode(Sha256::digest(serde_json::to_vec(&profile)?)));
        if !running && profile.local_access {
            value["runtime"]["portOccupied"] = json!(
                std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, profile.port,))
                    .is_err()
            );
        }
    }
    Ok(())
}
pub(super) async fn action(console: &Console, action: &str, value: Value) -> Result<Value> {
    let _write = console.acquire_write_gate().await;
    let mut state = console.gateway.lock().await;
    match action {
        "start" => {
            ensure!(value.is_null(), "启动请求包含不支持的字段");
            state.start(console).await?;
            Ok(json!({"started":true}))
        }
        "stop" => {
            ensure!(value.is_null(), "停止请求包含不支持的字段");
            state.stop().await?;
            Ok(json!({"stopped":true}))
        }
        "pairing" => {
            use base64::{Engine, engine::general_purpose::STANDARD};
            let mut grant = state
                .running
                .as_ref()
                .context("请先启动网关")?
                .pairing(serde_json::from_value::<Pairing>(value)?)?;
            if let Some(url) = grant["url"].as_str() {
                let image = qrcode::QrCode::new(url)?
                    .render::<qrcode::render::svg::Color>()
                    .min_dimensions(320, 320)
                    .build();
                grant["image"] = json!(format!(
                    "data:image/svg+xml;base64,{}",
                    STANDARD.encode(image)
                ));
            }
            Ok(grant)
        }
        "devices" => state
            .running
            .as_ref()
            .context("请先启动网关")?
            .auth_devices(serde_json::from_value::<AuthDevicesCommand>(value)?),
        _ => anyhow::bail!("不支持的网关操作"),
    }
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct NetworkChange {
    data_dir: String,
    setting: String,
    value: Value,
    confirmation: Option<Uuid>,
}
pub(super) async fn network(console: &Console, value: Value) -> Result<Value> {
    let request: NetworkChange = serde_json::from_value(value.clone()).context("网络设置无效")?;
    ensure!(
        Path::new(&request.data_dir) == console.directory.root(),
        "资料目录已变化，请刷新"
    );
    let _write = console.acquire_write_gate().await;
    let mut state = console.gateway.lock().await;
    let previous = console.directory.read().context("请先设置登录密码")?;
    let mut profile = previous.clone();
    match request.setting.as_str() {
        "port" => profile.port = serde_json::from_value(request.value)?,
        "lan" => profile.lan = serde_json::from_value(request.value)?,
        "lanInterfaces" => profile.lan_interfaces = serde_json::from_value(request.value)?,
        "localAccess" => profile.local_access = serde_json::from_value(request.value)?,
        _ => anyhow::bail!("当前网关尚未提供此网络设置"),
    }
    profile.validate()?;
    if let Some(confirmation) = state.confirm(value, &previous)? {
        return Ok(confirmation);
    }
    let restart = state
        .running
        .as_ref()
        .is_some_and(RunningGateway::is_running);
    state.stop().await?;
    if let Err(error) = console.directory.save(&profile) {
        if restart {
            state.start(console).await?;
        }
        return Err(error);
    }
    let restart_error = if restart {
        state
            .start(console)
            .await
            .err()
            .map(|error| error.to_string())
    } else {
        None
    };
    let _ = request.confirmation;
    Ok(json!({"applied":true,"restartError":restart_error}))
}
pub(super) async fn save(console: &Console, value: Value) -> Result<Value> {
    let _write = console.acquire_write_gate().await;
    let mut state = console.gateway.lock().await;
    if console.directory.configured()
        && let Some(confirmation) = state.confirm(value.clone(), &console.directory.read()?)?
    {
        return Ok(confirmation);
    }
    let restart = state
        .running
        .as_ref()
        .is_some_and(RunningGateway::is_running);
    state.stop().await?;
    let mut fields = value;
    fields
        .as_object_mut()
        .context("设置请求无效")?
        .remove("confirmation");
    if fields.get("auth").is_none() {
        let profile = console
            .directory
            .read()
            .context("请先在「设备 → 登录设置」设置新密码")?;
        fields["auth"] = json!({"mode":"password","username":profile.username,
            "sessionHours":profile.session_hours,"password":""});
    }
    let startup = super::take_login_startup_setting(&mut fields)?;
    let profiles = console.local_profiles();
    let result = tokio::task::spawn_blocking(move || {
        super::save(&profiles, fields)?;
        if let Some(enabled) = startup {
            super::apply_login_startup(enabled)?;
        }
        Ok::<_, anyhow::Error>(())
    })
    .await?;
    if let Err(error) = result {
        if restart {
            state.start(console).await?;
        }
        return Err(error);
    }
    if restart {
        state.start(console).await?;
    }
    drop(state);
    console.snapshot().await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PasswordChange {
    data_dir: String,
    password_revision: Option<String>,
    instance_id: Option<Uuid>,
    password: zeroize::Zeroizing<String>,
    revoke_bound_devices: bool,
    confirmation: Option<Uuid>,
}
fn password_revision(profile: &Profile) -> Result<String> {
    Ok(hex::encode(Sha256::digest(serde_json::to_vec(profile)?)))
}
pub(super) async fn password(console: &Console, value: Value) -> Result<Value> {
    let request: PasswordChange = serde_json::from_value(value.clone())?;
    ensure!(
        Path::new(&request.data_dir) == console.directory.root(),
        "资料目录已变化，请刷新"
    );
    let _write = console.acquire_write_gate().await;
    let mut state = console.gateway.lock().await;
    let current = state
        .running
        .as_ref()
        .filter(|gateway| gateway.is_running())
        .map(RunningGateway::instance);
    ensure!(
        current == request.instance_id,
        "网关实例已变化，请重新打开密码设置"
    );
    let mut profile = if console.directory.configured() {
        let profile = console.directory.read()?;
        ensure!(
            request.password_revision.as_deref() == Some(password_revision(&profile)?.as_str()),
            "登录设置已变化，请重新打开密码设置"
        );
        if let Some(confirmation) = state.confirm(value, &profile)? {
            return Ok(confirmation);
        }
        profile
    } else {
        ensure!(
            request.password_revision.is_none() && request.confirmation.is_none(),
            "登录设置已变化"
        );
        Profile::new(console.default_home.clone(), 8787, &request.password)?
    };
    profile.set_password(&request.password)?;
    profile.validate()?;
    state.stop().await?;
    let saved = bridge_gateway::save_gateway_password(
        &console.directory,
        &profile,
        request.revoke_bound_devices,
    );
    if let Err(error) = saved {
        if current.is_some() {
            state.start(console).await?;
        }
        return Err(error);
    }
    let restart_error = if current.is_some() {
        state
            .start(console)
            .await
            .err()
            .map(|error| error.to_string())
    } else {
        None
    };
    Ok(
        json!({"saved":true,"passwordRevision":password_revision(&profile)?,"restartError":restart_error}),
    )
}
pub(super) async fn auth(console: &Console, value: Value) -> Result<Value> {
    let fields = value.as_object().context("登录设置请求无效")?;
    ensure!(
        fields
            .keys()
            .all(|key| matches!(key.as_str(), "mode" | "username" | "sessionHours")),
        "登录设置包含不支持的字段"
    );
    ensure!(
        fields.get("mode").is_none_or(|mode| mode == "password"),
        "网关需要密码登录"
    );
    let _write = console.acquire_write_gate().await;
    let _state = console.gateway.lock().await;
    let mut profile = console.directory.read().context("请先设置新密码")?;
    if let Some(username) = fields.get("username") {
        profile.username = username.as_str().context("用户名无效")?.into();
    }
    if let Some(hours) = fields.get("sessionHours") {
        profile.session_hours = serde_json::from_value(hours.clone())?;
    }
    console.directory.save(&profile)?;
    Ok(
        json!({"auth":{"mode":"password","username":profile.username,"sessionHours":profile.session_hours},
        "passwordRevision":password_revision(&profile)?}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use bridge_storage::{DesktopTheme, Directory};

    fn fixture() -> Result<(tempfile::TempDir, Console, u16)> {
        let root = tempfile::tempdir()?;
        let home = root.path().join("codex");
        std::fs::create_dir(&home)?;
        let directory = Directory::open(root.path().join("profile"))?;
        let listener = std::net::TcpListener::bind("127.0.0.1:0")?;
        let port = listener.local_addr()?.port();
        directory.save(&Profile::new(home.clone(), port, "a-long-test-password")?)?;
        drop(listener);
        Ok((root, Console::new(directory, home)?, port))
    }

    #[tokio::test]
    async fn gateway_is_single_instance_allows_local_settings_and_releases_on_exit() -> Result<()> {
        let (_root, console, port) = fixture()?;
        console.action("start", Value::Null).await?;
        let first = console.snapshot().await?;
        assert_eq!(first["runtime"]["pid"], std::process::id());
        console.action("start", Value::Null).await?;
        assert_eq!(
            console.snapshot().await?["runtime"]["instanceId"],
            first["runtime"]["instanceId"]
        );
        console.directory.save_desktop_theme(DesktopTheme::Dark)?;
        let foreign = Directory::open(console.directory.root())?;
        assert!(foreign.save_desktop_theme(DesktopTheme::Light).is_err());
        let response = reqwest::Client::builder()
            .no_proxy()
            .build()?
            .get(format!("http://127.0.0.1:{port}/api/auth"))
            .send()
            .await?;
        assert_eq!(response.status(), reqwest::StatusCode::OK);
        console.shutdown_handle().shutdown().await?;
        let _released = std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, port))?;
        assert_eq!(console.snapshot().await?["runtime"]["running"], false);
        Ok(())
    }

    #[tokio::test]
    async fn running_network_change_requires_current_intent_and_restarts_on_new_port() -> Result<()>
    {
        let (_root, console, old_port) = fixture()?;
        console.action("start", Value::Null).await?;
        let reserve = std::net::TcpListener::bind("127.0.0.1:0")?;
        let port = reserve.local_addr()?.port();
        drop(reserve);
        let mut request = json!({"dataDir":console.directory.root(),"setting":"port","value":port});
        let confirmation = console.action("networkSettings", request.clone()).await?;
        assert!(confirmation["confirmation"].is_string());
        assert_eq!(console.directory.read()?.port, old_port);
        request["confirmation"] = confirmation["confirmation"].clone();
        let result = console.action("networkSettings", request.clone()).await?;
        assert_eq!(result["applied"], true);
        assert_eq!(result["restartError"], Value::Null);
        assert_eq!(console.directory.read()?.port, port);
        assert!(console.action("networkSettings", request).await.is_err());
        let _released = std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, old_port))?;
        console.action("stop", Value::Null).await?;
        Ok(())
    }

    #[tokio::test]
    async fn password_dialog_initializes_profile_and_rejects_stale_revision() -> Result<()> {
        let root = tempfile::tempdir()?;
        let home = root.path().join("codex");
        std::fs::create_dir(&home)?;
        let console = Console::new(Directory::open(root.path().join("profile"))?, home)?;
        let request = json!({"dataDir":console.directory.root(),"passwordRevision":null,
            "instanceId":null,"password":"a-long-test-password","revokeBoundDevices":true});
        let saved = console.action("changePassword", request.clone()).await?;
        assert_eq!(saved["saved"], true);
        assert!(
            console
                .directory
                .read()?
                .verify("admin", "a-long-test-password")
        );
        assert!(console.action("changePassword", request).await.is_err());
        console
            .action(
                "save",
                json!({"preferences":{"codexHome":console.default_home}}),
            )
            .await?;
        assert!(
            console
                .directory
                .read()?
                .verify("admin", "a-long-test-password")
        );
        Ok(())
    }
}
