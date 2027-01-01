//! Only an explicit launch from the original local panel creates an owner.
//! Neither an executable match nor a previously saved PID can grant control.
use crate::{
    client_profiles::ClientProfiles,
    verified_path::{directory_identity, directory_metadata},
};
use anyhow::{Context, Result, bail, ensure};
use bridge_platform::{HarnessProgram, HarnessWebProcess, LocalDirectoryIdentity};
use bridge_providers::deepseek::web::announced;
#[cfg(test)]
use bridge_providers::deepseek::web::entry;
use bridge_storage::{HarnessConfig, HarnessConfigStore};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    path::Path,
    process::ChildStdout,
    sync::{Arc, Mutex as StdMutex},
    time::{Duration, Instant},
};
use tauri::{AppHandle, Manager, Url, WebviewUrl, WebviewWindowBuilder, webview::Cookie};
use tokio::{
    sync::{Mutex, OwnedMutexGuard},
    task::spawn_blocking,
};
use uuid::Uuid;

#[cfg(test)]
mod tests;

const CHANGED: &str = "Harness 程序或配置已变化，请刷新后重新确认";
const GONE: &str = "原 Harness 实例已结束或监听地址已变化，请刷新状态";
const INVALID: &str = "无法核验 Harness 官方 Web 启动信息";
const LOGIN: &str = "Harness 官方 Web 登录失败，请检查程序版本";
const UNAVAILABLE: &str = "请从本机主窗口操作 Harness";

#[derive(Deserialize)]
#[serde(
    tag = "action",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
enum Request {
    Start {
        ticket: Uuid,
    },
    Stop {
        owner_id: Uuid,
        tasks_confirmed: bool,
    },
    Open {
        owner_id: Uuid,
    },
}

#[derive(PartialEq, Eq)]
struct Snapshot {
    config: HarnessConfig,
    program: HarnessProgram,
    workspace: LocalDirectoryIdentity,
    home: LocalDirectoryIdentity,
    create_home: bool,
}

impl Snapshot {
    fn read(profiles: &ClientProfiles) -> Result<Self> {
        let config = HarnessConfigStore::new(&profiles.directory).load()?;
        let program = HarnessProgram::inspect(Path::new(&config.executable))?;
        let workspace = directory_identity(Path::new(&config.workspace))?;
        let path = Path::new(&config.home);
        profiles.check_harness_home(path)?;
        let create_home = directory_metadata(path)?.is_none();
        let home = directory_identity(if create_home {
            path.parent().context(CHANGED)?
        } else {
            path
        })?;
        ensure!(!program.running()?, "请先退出已运行的 Harness");
        Ok(Self {
            config,
            program,
            workspace,
            home,
            create_home,
        })
    }

    fn prompt(&self) -> String {
        format!(
            "启动本机 Harness 官方 Web？\n程序：{}\n运行时：{}\n工作目录：{}\n数据目录：{}\n\n停止 Harness 或退出 Bridge 会结束此实例的任务。",
            self.config.executable,
            self.program.host().display(),
            self.config.workspace,
            self.config.home
        )
    }

    fn launch(self, profiles: &ClientProfiles) -> Result<(HarnessWebProcess, ChildStdout)> {
        let _lock = profiles.directory.lock()?;
        ensure!(Self::read(profiles)? == self, CHANGED);
        let home = Path::new(&self.config.home);
        if self.create_home {
            std::fs::create_dir(home).context("无法创建 Harness 数据目录")?;
            ensure!(
                directory_identity(home.parent().context(CHANGED)?)? == self.home,
                CHANGED
            );
            directory_identity(home)?;
            profiles.check_harness_home(home)?;
        }
        self.program.launch(Path::new(&self.config.workspace), home)
    }
}

struct Review {
    id: Uuid,
    expires: Instant,
    snapshot: Snapshot,
}

#[derive(Default)]
struct State {
    review: Option<Review>,
    active: Option<Instance>,
}

#[derive(Clone, Default)]
pub(crate) struct Panel(Arc<Mutex<State>>);

impl Panel {
    pub(crate) async fn action(
        &self,
        profiles: ClientProfiles,
        app: Option<AppHandle>,
        value: Value,
        write: OwnedMutexGuard<()>,
    ) -> Result<Value> {
        let mut state = self.0.lock().await;
        if let Some(instance) = &mut state.active {
            if value["action"] == "stop" {
                let Request::Stop {
                    owner_id,
                    tasks_confirmed: true,
                } = serde_json::from_value(value).context(GONE)?
                else {
                    bail!(GONE)
                };
                ensure!(instance.id == owner_id, GONE);
                state.active.take().context(GONE)?.stop().await?;
                return state
                    .refresh(profiles, json!({"action":"status"}), write)
                    .await;
            }
            if instance.live()? {
                if value["action"] == "open" {
                    let Request::Open { owner_id } = serde_json::from_value(value).context(GONE)?
                    else {
                        bail!(GONE)
                    };
                    ensure!(instance.id == owner_id, GONE);
                    instance.open(app.as_ref().context(UNAVAILABLE)?)?;
                } else {
                    ensure!(
                        value == json!({"action":"status"}),
                        "请先停止本次启动的 Harness"
                    );
                }
                return Ok(instance.status());
            }
            state.active.take().context(GONE)?.stop().await?;
        }
        if value["action"] != "start" {
            return state.refresh(profiles, value, write).await;
        }
        let Request::Start { ticket } = serde_json::from_value(value).context(CHANGED)? else {
            bail!(CHANGED)
        };
        let review = state.review.take().context(CHANGED)?;
        ensure!(
            ticket == review.id && review.expires > Instant::now(),
            CHANGED
        );
        let app = app.context(UNAVAILABLE)?;
        if !crate::confirmation::ask(
            &app,
            "DeepSeek Harness",
            review.snapshot.prompt(),
            "启动 Harness",
            "取消",
        )
        .await?
        {
            return state
                .refresh(profiles, json!({"action":"status"}), write)
                .await;
        }
        self.start(&mut state, profiles, review, Some(app), write)
            .await
    }

    async fn start(
        &self,
        state: &mut State,
        profiles: ClientProfiles,
        review: Review,
        app: Option<AppHandle>,
        write: OwnedMutexGuard<()>,
    ) -> Result<Value> {
        ensure!(
            review.expires > Instant::now() && state.active.is_none(),
            CHANGED
        );
        let config = review.snapshot.config.clone();
        let (process, output) = spawn_blocking(move || {
            let _write = write;
            review.snapshot.launch(&profiles)
        })
        .await??;
        let instance = Instance::ready(process, output, config, app).await?;
        let id = instance.id;
        let status = instance.status();
        state.active = Some(instance);
        let weak = Arc::downgrade(&self.0);
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(2)).await;
                let Some(panel) = weak.upgrade() else { break };
                let mut state = panel.lock().await;
                let Some(instance) = &state.active else { break };
                if instance.id != id {
                    break;
                }
                if matches!(instance.live(), Ok(false)) {
                    if let Some(stale) = state.active.take() {
                        let _ = stale.stop().await;
                    }
                    break;
                }
            }
        });
        Ok(status)
    }

    pub(crate) async fn shutdown(&self) -> Result<()> {
        let mut state = self.0.lock().await;
        state.review = None;
        if let Some(instance) = state.active.take() {
            instance.stop().await?;
        }
        Ok(())
    }
}

impl State {
    async fn refresh(
        &mut self,
        profiles: ClientProfiles,
        value: Value,
        write: OwnedMutexGuard<()>,
    ) -> Result<Value> {
        self.review = None;
        let (mut response, snapshot) = spawn_blocking(move || {
            let _write = write;
            let response = super::action(&profiles.directory, profiles.legacy.as_deref(), value)?;
            let snapshot =
                if response["state"] == "stopped" && response["config"]["executable"] != "" {
                    Snapshot::read(&profiles).ok()
                } else {
                    None
                };
            Ok::<_, anyhow::Error>((response, snapshot))
        })
        .await??;
        if let Some(snapshot) = snapshot {
            ensure!(
                serde_json::to_value(&snapshot.config)? == response["config"],
                CHANGED
            );
            let id = Uuid::new_v4();
            response["startTicket"] = json!(id);
            self.review = Some(Review {
                id,
                snapshot,
                expires: Instant::now() + Duration::from_secs(300),
            });
        } else if response["state"] == "running" {
            response["launchBlocker"] = json!("Harness 已在外部运行");
        } else if response["state"] == "stopped" && response["config"]["executable"] != "" {
            response["launchBlocker"] = json!("请检查 dsh 程序、工作目录和独立数据目录");
        }
        Ok(response)
    }
}

struct Instance {
    id: Uuid,
    config: HarnessConfig,
    process: Arc<StdMutex<Option<HarnessWebProcess>>>,
    profile: Option<tempfile::TempDir>,
    app: Option<AppHandle>,
    port: u16,
    cookie: Cookie<'static>,
}

impl Instance {
    async fn ready(
        mut process: HarnessWebProcess,
        output: ChildStdout,
        config: HarnessConfig,
        app: Option<AppHandle>,
    ) -> Result<Self> {
        let (port, token) = announced(output).await?;
        ensure!(process.owns_listener(port)?, INVALID);
        let cookie = authenticate(port, &token)
            .await
            .map_err(|_| anyhow::anyhow!(LOGIN))?;
        ensure!(process.owns_listener(port)?, INVALID);
        Ok(Self {
            id: Uuid::new_v4(),
            config,
            process: Arc::new(StdMutex::new(Some(process))),
            profile: None,
            app,
            port,
            cookie,
        })
    }

    fn live(&self) -> Result<bool> {
        self.process
            .lock()
            .map_err(|_| anyhow::anyhow!(GONE))?
            .as_mut()
            .context(GONE)?
            .owns_listener(self.port)
    }

    fn status(&self) -> Value {
        let mut status = super::status(self.config.clone(), Some(true));
        status["ownerId"] = json!(self.id);
        status
    }

    fn label(&self) -> String {
        format!("harness-web-{}", self.id)
    }

    fn open(&mut self, app: &AppHandle) -> Result<()> {
        let label = self.label();
        if let Some(window) = app.get_webview_window(&label) {
            window.show()?;
            window.set_focus()?;
            return Ok(());
        }
        let port = self.port;
        let process = Arc::downgrade(&self.process);
        let root = Url::parse(&format!("http://127.0.0.1:{port}/"))?;
        let origin = root.origin();
        if self.profile.is_none() {
            self.profile = Some(tempfile::Builder::new().prefix("cmb-harness-").tempdir()?);
        }
        let profile = self.profile.as_ref().context(UNAVAILABLE)?;
        let window =
            WebviewWindowBuilder::new(app, label, WebviewUrl::External(Url::parse("about:blank")?))
                .title("DeepSeek Harness")
                .inner_size(1100.0, 850.0)
                .visible(false)
                .incognito(true)
                .data_directory(profile.path().to_owned())
                .devtools(false)
                .on_new_window(|_, _| tauri::webview::NewWindowResponse::Deny)
                .on_navigation(move |url| {
                    url.as_str() == "about:blank"
                        || (url.origin() == origin
                            && url.username().is_empty()
                            && url.password().is_none()
                            && process.upgrade().is_some_and(|owner| {
                                owner.lock().is_ok_and(|mut p| {
                                    p.as_mut().is_some_and(|process| {
                                        process.owns_listener(port).unwrap_or(false)
                                    })
                                })
                            }))
                })
                .build()
                .context("无法打开 Harness 官方 Web 窗口")?;
        let result = (|| -> Result<()> {
            ensure!(self.live()?, GONE);
            window
                .set_cookie(self.cookie.clone())
                .map_err(|_| anyhow::anyhow!(LOGIN))?;
            window.navigate(root)?;
            window.show()?;
            window.set_focus()?;
            Ok(())
        })();
        if result.is_err() {
            let _ = window.destroy();
        }
        result
    }

    async fn stop(self) -> Result<()> {
        if let Some(window) = self
            .app
            .as_ref()
            .and_then(|app| app.get_webview_window(&self.label()))
        {
            let _ = window.destroy();
        }
        let process = self
            .process
            .lock()
            .map_err(|_| anyhow::anyhow!(GONE))?
            .take()
            .context(GONE)?;
        spawn_blocking(move || {
            process.stop()?;
            if let Some(profile) = self.profile {
                // WebView2 releases its data directory asynchronously after
                // DestroyWindow. Keep the private TempDir alive until then.
                let deadline = Instant::now() + Duration::from_secs(8);
                while profile.path().exists() && Instant::now() < deadline {
                    std::thread::sleep(Duration::from_millis(200));
                    if std::fs::remove_dir_all(profile.path()).is_ok() {
                        return Ok(());
                    }
                }
                if profile.path().try_exists()? {
                    profile
                        .close()
                        .context("Harness 已停止，请检查临时浏览数据目录")?;
                }
            }
            Ok(())
        })
        .await?
    }
}

async fn authenticate(port: u16, token: &str) -> Result<Cookie<'static>> {
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(6))
        .build()?;
    let response = client
        .get(format!("http://127.0.0.1:{port}/"))
        .query(&[("token", token)])
        .send()
        .await?;
    let headers = response.headers();
    ensure!(
        response.status() == 303
            && matches!(
                headers.get("location").and_then(|h| h.to_str().ok()),
                Some("./" | "/")
            ),
        LOGIN
    );
    let mut values = headers.get_all("set-cookie").iter();
    let raw = values.next().context(LOGIN)?.to_str()?;
    ensure!(values.next().is_none() && raw.len() <= 4096, LOGIN);
    let mut cookie = Cookie::parse(raw.to_owned())?;
    ensure!(
        cookie.name().starts_with("dsh-auth-")
            && !cookie.value().is_empty()
            && cookie.domain().is_none()
            && cookie.path() == Some("/")
            && cookie.http_only() == Some(true),
        LOGIN
    );
    cookie.set_domain("127.0.0.1");
    cookie.unset_expires();
    cookie.set_max_age(None);
    Ok(cookie)
}
