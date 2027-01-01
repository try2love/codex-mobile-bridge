use crate::zcode_login_window::{LoginCompletion, ZcodeLoginWindow};
use anyhow::{Context, Result, ensure};
use bridge_storage::{Directory, ZcodeLoginWriteGuard};
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};
use tauri::{Manager, webview::PageLoadEvent};
use uuid::Uuid;

const JWT: &str = "fixture-only-native.jwt";
const NAME: &str = "Fixture ACL checked";
const SCRIPT: &str = r#"(async () => {
  if (location.origin !== 'https://zcode.z.ai' || location.pathname !== '/remote/v4') return;
  const invoke = window.__TAURI__?.core?.invoke;
  if (typeof invoke !== 'function') throw Error('Native IPC is missing');
  let denied = false;
  try { await invoke('desktop_action', {action: 'snapshot', value: null}); }
  catch (error) { denied = /not allowed|denied|forbidden|permission/i.test(String(error)); }
  if (!denied) throw Error('Remote desktop action was not rejected by the permission gate');
  const current = {
    version: 1, provider: 'zai', revision: 'native-fixture',
    userInfo: {id: 'native-fixture-user', username: 'fixture', displayName: 'Fixture ACL checked'},
    zcodeJwtToken: 'fixture-only-native.jwt'
  };
  // Reproduce the official callback and its appReturnTo serialization without authorizing an account.
  const saved = new URLSearchParams(location.search);
  const target = new URL(location.pathname, location.origin);
  for (const key of ['app_version', 'sid', 'mid', 'name']) {
    if (saved.has(key)) target.searchParams.set(key, saved.get(key));
  }
  if (target.searchParams.get('app_version') !== '4.2.0') throw Error('Unexpected login page');
  history.replaceState(history.state, '', target.href + '&state=fixture&code=fixture');
  localStorage.setItem('oauth:browser_session', JSON.stringify({...current, zcodeJwtToken: 'callback-fixture.jwt'}));
  await Promise.resolve();
  localStorage.removeItem('oauth:browser_session');
  history.replaceState(history.state, '', target.href);
  // A fallback would consume the one-shot challenge before the valid session.
  localStorage.setItem('oauth:active_provider', 'zai');
  localStorage.setItem('zcodejwttoken', 'stale-fixture.jwt');
  await Promise.resolve();
  localStorage.setItem('oauth:browser_session', JSON.stringify({...current, version: 0, zcodeJwtToken: 'stale-fixture.jwt'}));
  await Promise.resolve();
  localStorage.setItem('oauth:browser_session', JSON.stringify(current));
})().catch(() => {});"#;

struct Smoke {
    _root: tempfile::TempDir,
    directory: Directory,
    user_home: PathBuf,
    login: ZcodeLoginWindow,
    injected: AtomicBool,
    done: AtomicBool,
}

impl Smoke {
    fn finish(&self, app: &tauri::AppHandle, code: i32, stage: &str) {
        if !self.done.swap(true, Ordering::SeqCst) {
            println!(
                "{}",
                json!({"nativeLoginCompletion": code == 0, "stage": stage,
                    "pageLoaded": self.injected.load(Ordering::SeqCst),
                    "syntheticCredentials": true, "realAccountUsed": false})
            );
            app.exit(code);
        }
    }
}

#[tauri::command]
fn desktop_action(app: tauri::AppHandle, state: tauri::State<'_, Smoke>) -> Result<Value, String> {
    state.finish(&app, 1, "remote-desktop-command-reached-handler");
    Err("Remote desktop commands must be rejected before dispatch".into())
}

#[tauri::command(rename_all = "camelCase")]
async fn zcode_login_complete(
    window: tauri::WebviewWindow,
    app: tauri::AppHandle,
    state: tauri::State<'_, Smoke>,
    flow_id: String,
    session: bridge_zcode::BrowserSession,
) -> Result<Value, String> {
    let result = (|| -> Result<Value> {
        let (jwt, provider, name) = session.into_login()?;
        ensure!(
            name == NAME && provider == "zai",
            "Synthetic login fields changed"
        );
        ensure!(
            jwt.with_secret(|value| value == JWT),
            "Synthetic login token changed"
        );
        let status = state.login.complete(LoginCompletion {
            window: &window,
            directory: &state.directory,
            legacy_data_dir: None,
            user_home: &state.user_home,
            flow_id: flow_id.parse::<Uuid>()?,
            jwt,
            provider,
            name,
            connected: false,
        })?;
        ensure!(status["state"] == "complete" && status["configured"] == true);
        ensure!(!state.login.has_pending()?);
        let path = bridge_storage::zcode_login_path(state.directory.root());
        ensure!(bridge_storage::with_zcode_login(&path, |secret| {
            secret.provider() == "zai" && secret.name() == NAME && secret.with_jwt(|jwt| jwt == JWT)
        })?);
        let guard = ZcodeLoginWriteGuard::capture(&path)?;
        ensure!(bridge_storage::clear_zcode_login_guarded(&path, &guard)?);
        ensure!(!bridge_storage::read_zcode_login_status(&path)?.configured);
        Ok(
            json!({"configured": false, "remoteDesktopActionDenied": true,
            "productionCaptureUsed": true, "savedAndForgotten": true}),
        )
    })();
    match result {
        Ok(status) => {
            state.finish(&app, 0, "completion-and-forget-verified");
            Ok(status)
        }
        Err(_) => {
            state.finish(&app, 1, "production-completion-or-storage-failed");
            Err("Native synthetic login verification failed".into())
        }
    }
}

pub(super) fn run() -> Result<()> {
    let isolated_home = std::env::var_os("CMB_NATIVE_FIXTURE_HOME")
        .context("Missing isolated native fixture environment")?;
    let isolated_home = PathBuf::from(isolated_home).canonicalize()?;
    #[cfg(target_os = "macos")]
    let homes = ["HOME", "CFFIXED_USER_HOME"];
    #[cfg(windows)]
    let homes = ["USERPROFILE", "HOME"];
    #[cfg(target_os = "linux")]
    let homes = ["HOME"];
    for name in homes {
        ensure!(
            PathBuf::from(std::env::var_os(name).context("Missing isolated home")?)
                .canonicalize()?
                == isolated_home,
            "Native fixture home is not isolated"
        );
    }
    ensure!(
        std::env::temp_dir()
            .canonicalize()?
            .starts_with(&isolated_home)
    );
    #[cfg(windows)]
    let private_dirs = ["APPDATA", "LOCALAPPDATA", "WEBVIEW2_USER_DATA_FOLDER"];
    #[cfg(target_os = "linux")]
    let private_dirs = [
        "XDG_CONFIG_HOME",
        "XDG_DATA_HOME",
        "XDG_CACHE_HOME",
        "XDG_RUNTIME_DIR",
    ];
    #[cfg(any(windows, target_os = "linux"))]
    for name in private_dirs {
        let path =
            PathBuf::from(std::env::var_os(name).context("Missing private profile directory")?);
        ensure!(
            path.canonicalize()?.starts_with(&isolated_home),
            "Profile outside native fixture"
        );
    }
    let root = tempfile::tempdir()?;
    let base = root.path().canonicalize()?;
    let directory = Directory::open(base.join("profile"))?;
    let user_home = base.join("home");
    let zcode = user_home.join(".zcode/v2");
    std::fs::create_dir_all(&zcode)?;
    let mid = format!("native-fixture-{}", Uuid::new_v4());
    std::fs::write(
        zcode.join("telemetry-state.json"),
        serde_json::to_vec(&json!({"deviceMid":mid}))?,
    )?;
    let link = crate::zcode_mid::verify_link(
        &format!("https://zcode.z.ai/remote/v4?mid={mid}&name=Demo%20PC&sid=native-fixture"),
        None,
        &user_home,
    )?;
    crate::zcode_mid::write_saved_link(&directory.root().join("zcode-official.json"), &link)?;
    let mut context = tauri::generate_context!();
    context.config_mut().app.windows.clear();
    let app = tauri::Builder::default()
        .manage(Smoke {
            _root: root,
            directory,
            user_home,
            login: ZcodeLoginWindow::default(),
            injected: AtomicBool::new(false),
            done: AtomicBool::new(false),
        })
        .invoke_handler(tauri::generate_handler![
            desktop_action,
            zcode_login_complete
        ])
        .on_page_load(|webview, payload| {
            if webview.label() != "zcode-login"
                || !matches!(payload.event(), PageLoadEvent::Finished)
                || payload.url().scheme() != "https"
                || payload.url().host_str() != Some("zcode.z.ai")
                || payload.url().path() != "/remote/v4"
            {
                return;
            }
            let app = webview.app_handle();
            let state = app.state::<Smoke>();
            if !state.injected.swap(true, Ordering::SeqCst) && webview.eval(SCRIPT).is_err() {
                state.finish(app, 1, "native-page-injection-failed");
            }
        })
        .setup(move |app| {
            let state = app.state::<Smoke>();
            state
                .login
                .start(app.handle(), &state.directory, link.clone())?;
            let handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                tokio::time::sleep(Duration::from_secs(45)).await;
                handle
                    .state::<Smoke>()
                    .finish(&handle, 1, "native-login-timeout");
            });
            Ok(())
        })
        .build(context)?;
    app.run(|app, event| {
        if let tauri::RunEvent::ExitRequested { code, api, .. } = event
            && (code.is_none() || !app.state::<Smoke>().done.load(Ordering::SeqCst))
        {
            api.prevent_exit();
        }
    });
    Ok(())
}
