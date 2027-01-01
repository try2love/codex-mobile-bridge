use crate::zcode_mid::{read_saved_link, verify_link};
use anyhow::{Context, Result, ensure};
use bridge_storage::{Directory, ZcodeLoginWriteGuard};
use bridge_zcode::{LoginChallenge, LoginFlowGuard, OfficialJwt, RemoteLink};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex as StdMutex},
    time::Instant,
};
use tauri::{AppHandle, Manager, WebviewWindow};
use uuid::Uuid;

const LOGIN_WINDOW_LABEL: &str = "zcode-login";
// The unversioned page can still serve a build without browser_session.
const LOGIN_WEB_VERSION: &str = "4.2.0";
const LOGIN_ORIGINS: [&str; 7] = [
    "https://zcode.z.ai",
    "https://chat.z.ai",
    "https://zchat.z.ai",
    "https://bigmodel.cn",
    "https://open.bigmodel.cn",
    "https://accounts.google.com",
    "https://github.com",
];

struct PendingLogin {
    challenge: LoginChallenge,
    link: RemoteLink,
    auth_path: PathBuf,
    link_path: PathBuf,
    auth_guard: ZcodeLoginWriteGuard,
    link_guard: ZcodeLoginWriteGuard,
    window: Option<WebviewWindow>,
}

pub(crate) struct LoginCompletion<'a> {
    pub(crate) window: &'a WebviewWindow,
    pub(crate) directory: &'a Directory,
    pub(crate) legacy_data_dir: Option<&'a Path>,
    pub(crate) user_home: &'a Path,
    pub(crate) flow_id: Uuid,
    pub(crate) jwt: OfficialJwt,
    pub(crate) provider: String,
    pub(crate) name: String,
    pub(crate) connected: bool,
}

struct LoginState {
    guard: LoginFlowGuard,
    phase: &'static str,
    pending: Option<PendingLogin>,
}

#[derive(Clone)]
pub(crate) struct ZcodeLoginWindow {
    state: Arc<StdMutex<LoginState>>,
}

impl Default for ZcodeLoginWindow {
    fn default() -> Self {
        Self {
            state: Arc::new(StdMutex::new(LoginState {
                guard: LoginFlowGuard::new(),
                phase: "idle",
                pending: None,
            })),
        }
    }
}

impl ZcodeLoginWindow {
    pub(crate) fn has_pending(&self) -> Result<bool> {
        let (pending, closed_window) = {
            let mut state = self
                .state
                .lock()
                .map_err(|_| anyhow::anyhow!("ZCode login state is unavailable"))?;
            let expired = state
                .pending
                .as_ref()
                .is_some_and(|pending| pending.challenge.is_expired(Instant::now()));
            let closed_window = if expired {
                state.pending.take().and_then(|pending| {
                    let _ = state.guard.cancel(pending.challenge.flow_id());
                    state.phase = "expired";
                    pending.window
                })
            } else {
                None
            };
            (state.pending.is_some(), closed_window)
        };
        if let Some(window) = closed_window {
            let _ = window.close();
        }
        Ok(pending)
    }

    pub(crate) fn status(&self, directory: &Directory, connected: bool) -> Result<Value> {
        let path = bridge_storage::zcode_login_path(directory.root());
        let login = bridge_storage::read_zcode_login_status(&path)?;
        let (phase, flow_id, closed_window) = {
            let mut state = self
                .state
                .lock()
                .map_err(|_| anyhow::anyhow!("ZCode login status is unavailable"))?;
            let expired = state
                .pending
                .as_ref()
                .is_some_and(|pending| pending.challenge.is_expired(Instant::now()));
            if expired {
                if let Some(pending) = state.pending.take() {
                    let flow_id = pending.challenge.flow_id();
                    let _ = state.guard.cancel(flow_id);
                    state.phase = "expired";
                    let window = pending.window;
                    (state.phase, None, window)
                } else {
                    (state.phase, None, None)
                }
            } else {
                (
                    state.phase,
                    state
                        .pending
                        .as_ref()
                        .map(|pending| pending.challenge.flow_id().to_string()),
                    None,
                )
            }
        };
        if let Some(window) = closed_window {
            let _ = window.close();
        }
        Ok(login_status_value(
            true,
            phase,
            flow_id,
            login.configured,
            connected,
        ))
    }

    pub(crate) fn start(
        &self,
        app: &AppHandle,
        directory: &Directory,
        link: RemoteLink,
    ) -> Result<Value> {
        if let Some(window) = app.get_webview_window(LOGIN_WINDOW_LABEL) {
            let pending = self
                .state
                .lock()
                .map_err(|_| anyhow::anyhow!("ZCode login state is unavailable"))?
                .pending
                .is_some();
            if pending {
                window.show()?;
                window.set_focus()?;
                return self.status(directory, false);
            }
            let _ = window.close();
        }

        let auth_path = bridge_storage::zcode_login_path(directory.root());
        let link_path = directory.root().join("zcode-official.json");
        let auth_guard = ZcodeLoginWriteGuard::capture(&auth_path)?;
        let link_guard = ZcodeLoginWriteGuard::capture(&link_path)?;
        let link_value =
            read_saved_link(&link_path)?.context("请先保存此电脑的 ZCode 官方远控链接")?;
        ensure!(
            link_value == link.url,
            "ZCode 官方远控链接已变化，请刷新后重试"
        );

        let url = login_page(&link)?;
        let challenge = {
            let mut state = self
                .state
                .lock()
                .map_err(|_| anyhow::anyhow!("ZCode login state is unavailable"))?;
            ensure!(
                state.pending.is_none(),
                "ZCode login is already in progress"
            );
            let challenge = state
                .guard
                .begin_local_storage_capture(link_generation(&link.url), Instant::now())?;
            state.phase = "pending";
            challenge
        };
        let script = capture_script(challenge.flow_id());
        let state = Arc::clone(&self.state);
        let flow_id = challenge.flow_id();
        let on_window_event_state = Arc::clone(&state);
        let window = match tauri::WebviewWindowBuilder::new(
            app,
            LOGIN_WINDOW_LABEL,
            tauri::WebviewUrl::External(url),
        )
        .title("ZCode 官方登录")
        .inner_size(1000.0, 760.0)
        .visible(false)
        .incognito(true)
        .initialization_script(script)
        .on_navigation(allowed_login_navigation)
        .on_new_window(|url, _| {
            if allowed_login_navigation(&url) {
                tauri::webview::NewWindowResponse::Allow
            } else {
                tauri::webview::NewWindowResponse::Deny
            }
        })
        .build()
        {
            Ok(window) => window,
            Err(error) => {
                if let Ok(mut state) = state.lock() {
                    let _ = state.guard.cancel(flow_id);
                    state.pending = None;
                    state.phase = "failed";
                }
                return Err(error.into());
            }
        };
        window.on_window_event(move |event| {
            if matches!(event, tauri::WindowEvent::Destroyed)
                && let Ok(mut state) = on_window_event_state.lock()
                && state
                    .pending
                    .as_ref()
                    .is_some_and(|pending| pending.challenge.flow_id() == flow_id)
            {
                let _ = state.guard.cancel(flow_id);
                state.pending = None;
                state.phase = "cancelled";
            }
        });
        {
            let mut state = state
                .lock()
                .map_err(|_| anyhow::anyhow!("ZCode login state is unavailable"))?;
            ensure!(
                state
                    .pending
                    .as_ref()
                    .is_none_or(|pending| pending.challenge.flow_id() == flow_id),
                "ZCode login flow changed while opening the window"
            );
            state.pending = Some(PendingLogin {
                challenge,
                link,
                auth_path,
                link_path,
                auth_guard,
                link_guard,
                window: Some(window.clone()),
            });
        }
        if let Err(error) = window.show().and_then(|()| window.set_focus()) {
            if let Ok(mut state) = state.lock() {
                let _ = state.guard.cancel(flow_id);
                state.pending = None;
                state.phase = "failed";
            }
            let _ = window.close();
            return Err(error.into());
        }
        self.status(directory, false)
    }

    pub(crate) fn cancel(&self, directory: &Directory, flow_id: Uuid) -> Result<Value> {
        let window = {
            let mut state = self
                .state
                .lock()
                .map_err(|_| anyhow::anyhow!("ZCode login state is unavailable"))?;
            let pending = state
                .pending
                .as_ref()
                .context("ZCode login flow is no longer pending")?;
            ensure!(
                pending.challenge.flow_id() == flow_id,
                "ZCode login flow changed"
            );
            ensure!(state.guard.cancel(flow_id), "ZCode login flow changed");
            let window = state.pending.take().and_then(|pending| pending.window);
            state.phase = "cancelled";
            window
        };
        if let Some(window) = window {
            let _ = window.close();
        }
        self.status(directory, false)
    }

    pub(crate) fn complete(&self, request: LoginCompletion<'_>) -> Result<Value> {
        let LoginCompletion {
            window,
            directory,
            legacy_data_dir,
            user_home,
            flow_id,
            jwt,
            provider,
            name,
            connected,
        } = request;
        ensure!(
            window.label() == LOGIN_WINDOW_LABEL,
            "ZCode login window is invalid"
        );
        // WebView2 and WebKitGTK custom-protocol IPC supply only Origin to Tauri's ACL.
        // Verify the actual top-level document before consuming the challenge.
        let document = window.url()?;
        ensure!(
            is_login_capture_url(&document),
            "ZCode login page is invalid"
        );
        let path = bridge_storage::zcode_login_path(directory.root());
        let mut state = self
            .state
            .lock()
            .map_err(|_| anyhow::anyhow!("ZCode login state is unavailable"))?;
        let pending = state
            .pending
            .as_ref()
            .context("ZCode login flow is no longer pending")?;
        ensure!(
            pending.challenge.flow_id() == flow_id,
            "ZCode login flow changed"
        );
        ensure!(
            document == login_page(&pending.link)?,
            "ZCode login target changed"
        );
        pending.auth_guard.verify_current(&pending.auth_path)?;
        pending.link_guard.verify_current(&pending.link_path)?;
        let raw_link = read_saved_link(&pending.link_path)?
            .context("ZCode official link was removed during login")?;
        let current_link = verify_link(&raw_link, legacy_data_dir, user_home)?;
        ensure!(
            current_link.url == pending.link.url,
            "ZCode link changed during login"
        );
        ensure!(path == pending.auth_path, "ZCode login destination changed");
        let pending = state
            .pending
            .take()
            .context("ZCode login flow is no longer pending")?;
        let receipt = match state.guard.consume_local_storage_capture(
            flow_id,
            &provider,
            link_generation(&current_link.url),
            Instant::now(),
        ) {
            Ok(receipt) => receipt,
            Err(error) => {
                if matches!(
                    error,
                    bridge_zcode::LoginError::Expired
                        | bridge_zcode::LoginError::AlreadyConsumed
                        | bridge_zcode::LoginError::Cancelled
                        | bridge_zcode::LoginError::MissingChallenge
                ) {
                    state.phase = if error == bridge_zcode::LoginError::Expired {
                        "expired"
                    } else {
                        "failed"
                    };
                    drop(state);
                    if let Some(window) = pending.window {
                        let _ = window.close();
                    }
                    return Err(error.into());
                }
                state.pending = Some(pending);
                return Err(error.into());
            }
        };
        ensure!(receipt.flow_id() == flow_id, "ZCode login flow changed");
        let saved = jwt.with_secret(|secret| {
            bridge_storage::save_zcode_login_guarded(
                &pending.auth_path,
                &pending.auth_guard,
                secret,
                receipt.provider(),
                &name,
            )
        });
        if let Err(error) = saved {
            state.phase = "failed";
            drop(state);
            if let Some(window) = pending.window {
                let _ = window.close();
            }
            return Err(error);
        }
        state.phase = "complete";
        drop(state);
        let _ = pending.window.as_ref().map(WebviewWindow::close);
        let configured = bridge_storage::read_zcode_login_status(&path)?.configured;
        Ok(login_status_value(
            true, "complete", None, configured, connected,
        ))
    }
}

fn login_status_value(
    supported: bool,
    phase: &str,
    flow_id: Option<String>,
    configured: bool,
    connected: bool,
) -> Value {
    json!({
        "supported": supported,
        "state": phase,
        "flowId": flow_id,
        "configured": configured,
        "connected": connected
    })
}

fn link_generation(value: &str) -> u64 {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(value.as_bytes());
    u64::from_be_bytes(
        digest[..8]
            .try_into()
            .expect("sha256 prefix has eight bytes"),
    )
}

fn login_page(link: &RemoteLink) -> Result<tauri::Url> {
    let mut url = tauri::Url::parse(&link.url).context("ZCode login URL is invalid")?;
    // The web client serializes appReturnTo in this order, including after OAuth.
    let name = url
        .query_pairs()
        .find(|(key, _)| key == "name")
        .map(|(_, value)| value.into_owned());
    url.query_pairs_mut()
        .clear()
        .append_pair("app_version", LOGIN_WEB_VERSION)
        .append_pair("sid", &link.sid)
        .append_pair("mid", &link.mid);
    if let Some(name) = name {
        url.query_pairs_mut().append_pair("name", &name);
    }
    Ok(url)
}

fn allowed_login_navigation(url: &tauri::Url) -> bool {
    url.scheme() == "https"
        && url.username().is_empty()
        && url.password().is_none()
        && url.fragment().is_none()
        && (url.host_str() != Some("zcode.z.ai") || is_login_capture_url(url))
        && LOGIN_ORIGINS.contains(&url.origin().ascii_serialization().as_str())
}

fn is_login_capture_url(url: &tauri::Url) -> bool {
    url.scheme() == "https"
        && url.origin().ascii_serialization() == "https://zcode.z.ai"
        && url.path() == "/remote/v4"
        && url.username().is_empty()
        && url.password().is_none()
        && url.fragment().is_none()
}

fn capture_script(flow_id: Uuid) -> String {
    let flow_id = serde_json::to_string(&flow_id.to_string()).expect("UUID JSON serialization");
    format!(
        r#"(() => {{
  if (window.top !== window || window.location.origin !== 'https://zcode.z.ai' || window.location.pathname !== '/remote/v4') return;
  const flowId = {flow_id};
  let submitted = false;
  function readLogin() {{
    try {{
      const session = JSON.parse(localStorage.getItem('oauth:browser_session'));
      if (!session || session.version !== 1) return null;
      const {{version, revision, provider, userInfo, zcodeJwtToken}} = session;
      if (!['zai', 'zai_cn', 'bigmodel'].includes(provider) || typeof revision !== 'string' || !revision.trim() ||
          typeof userInfo?.id !== 'string' || !userInfo.id.trim() || userInfo.id.trim() === 'unknown' ||
          typeof userInfo.username !== 'string' || typeof userInfo.displayName !== 'string' ||
          typeof zcodeJwtToken !== 'string' || !zcodeJwtToken || zcodeJwtToken.length > 16384 || /[^\x21-\x7e]/.test(zcodeJwtToken)) return null;
      return {{version, revision, provider, zcodeJwtToken, userId: userInfo.id, name: userInfo.displayName || userInfo.username}};
    }} catch (_) {{ return null; }}
  }}
  async function tryCapture() {{
    if (submitted) return;
    // The callback writes the session before returning to the clean device URL.
    for (const key of new URLSearchParams(window.location.search).keys()) {{
      if (!['app_version', 'sid', 'mid', 'name'].includes(key)) return;
    }}
    const session = readLogin();
    if (!session) return;
    const invoke = window.__TAURI__?.core?.invoke;
    if (typeof invoke !== 'function') return;
    submitted = true;
    try {{
      await invoke('zcode_login_complete', {{flowId, session}});
    }} catch (_) {{ }}
  }}
  tryCapture();
  const setItem = Storage.prototype.setItem;
  Storage.prototype.setItem = function (key, value) {{
    const result = setItem.call(this, key, value);
    if (String(key) === 'oauth:browser_session') queueMicrotask(tryCapture);
    return result;
  }};
  setInterval(tryCapture, 1200);
}})();"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn login_window_navigation_is_https_allowlisted_and_capture_is_route_bound() {
        for url in [
            "https://zcode.z.ai/remote/v4?sid=session&mid=device",
            "https://chat.z.ai/api/oauth/authorize",
            "https://zchat.z.ai/api/oauth/authorize",
            "https://bigmodel.cn/login",
            "https://open.bigmodel.cn/login",
            "https://accounts.google.com/o/oauth2/auth",
            "https://github.com/login",
        ] {
            assert!(allowed_login_navigation(&tauri::Url::parse(url).unwrap()));
        }
        for url in [
            "http://zcode.z.ai/remote/v4",
            "https://zcode.z.ai.evil.test/remote/v4",
            "https://user@zcode.z.ai/remote/v4",
            "https://zcode.z.ai/",
            "https://zcode.z.ai/remote/v4-other",
            "https://zcode.z.ai/remote/v4#secret",
        ] {
            assert!(!allowed_login_navigation(&tauri::Url::parse(url).unwrap()));
        }
        assert!(is_login_capture_url(
            &tauri::Url::parse("https://zcode.z.ai/remote/v4?sid=session&mid=device").unwrap()
        ));
        for url in [
            "https://zcode.z.ai/other",
            "https://chat.z.ai/remote/v4",
            "https://zcode.z.ai/remote/v4#fragment",
        ] {
            assert!(!is_login_capture_url(&tauri::Url::parse(url).unwrap()));
        }
    }

    #[test]
    fn login_page_matches_the_official_return_url_without_changing_the_link() -> Result<()> {
        for suffix in ["", "&app_version=1.0.0"] {
            let saved = format!("https://zcode.z.ai/remote/v4?mid=m&name=a%20b&sid=s{suffix}");
            let link = bridge_zcode::parse_link(&saved)?;
            let url = login_page(&link)?;
            assert_eq!(
                url.query().unwrap(),
                "app_version=4.2.0&sid=s&mid=m&name=a+b"
            );
            assert_eq!(link.url, saved);
        }
        Ok(())
    }

    #[test]
    fn capture_script_is_flow_bound_and_never_writes_a_secret_to_the_main_window() {
        let flow_id = Uuid::new_v4();
        let script = capture_script(flow_id);
        assert!(script.contains(&flow_id.to_string()));
        assert!(script.contains("oauth:browser_session"));
        assert!(script.contains("session.version !== 1"));
        assert!(script.contains("zcode_login_complete"));
        assert!(script.contains("submitted = true"));
        assert!(script.contains("window.top !== window"));
        assert!(!script.contains("oauth:active_provider"));
        assert!(!script.contains("zcodejwttoken"));
        assert!(!script.contains("desktop_action"));
        assert!(!script.contains("bridge:events"));
    }

    fn pending_login(expired: bool) -> (ZcodeLoginWindow, Uuid, tempfile::TempDir) {
        let directory = tempfile::tempdir().unwrap();
        let auth_path = bridge_storage::zcode_login_path(directory.path());
        let link_path = directory.path().join("link.json");
        let auth_guard = ZcodeLoginWriteGuard::capture(&auth_path).unwrap();
        let link_guard = ZcodeLoginWriteGuard::capture(&link_path).unwrap();
        let login = ZcodeLoginWindow::default();
        let mut state = login.state.lock().unwrap();
        let started_at = if expired {
            Instant::now() - Duration::from_secs(11 * 60)
        } else {
            Instant::now()
        };
        let challenge = state
            .guard
            .begin_local_storage_capture(9, started_at)
            .unwrap();
        let flow_id = challenge.flow_id();
        state.phase = "pending";
        state.pending = Some(PendingLogin {
            challenge,
            link: RemoteLink {
                url: "https://zcode.z.ai/remote/v4?sid=synthetic&mid=synthetic".into(),
                sid: "synthetic".into(),
                mid: "synthetic".into(),
            },
            auth_path,
            link_path,
            auth_guard,
            link_guard,
            window: None,
        });
        drop(state);
        (login, flow_id, directory)
    }

    #[test]
    fn active_login_blocks_other_writes_and_expired_login_is_pruned() {
        let (active, _, _active_directory) = pending_login(false);
        assert!(active.has_pending().unwrap());

        let (expired, _, _expired_directory) = pending_login(true);
        assert!(!expired.has_pending().unwrap());
        let state = expired.state.lock().unwrap();
        assert_eq!(state.phase, "expired");
        assert!(state.pending.is_none());
    }
}
