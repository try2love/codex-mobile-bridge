//! Loopback-only startup fault fixture; serves production assets, never a real gateway.
use bridge_tools::{browser_fixtures::http_common, web_assets};

use anyhow::{Context, Result, bail};
use http_common::{
    HttpRequest, UPDATE_TOPICS, parse_update_specs, read_http_request, repo_root,
    write_http_response,
};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    env, fs,
    io::Write,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{io::BufReader, net::TcpListener};
use web_assets::{ServedAsset, VISUALIZE_SHELL_CSP, VISUALIZE_SHELL_PATH, WebAssets};

const DEFAULT_CSP: &str = "default-src 'self'; script-src 'self'; style-src 'self'; style-src-attr 'unsafe-inline'; img-src 'self' data:";

const BROWSER_CHECK_NAMES: &[&str] = &[
    "desktop-history.browser.js",
    "chat-reading-state.browser.js",
    "turn-fold.browser.js",
    "persistent-drafts.browser.js",
    "agent-model-settings.browser.js",
    "host-file-reference.browser.js",
    "session-menu.browser.js",
    "cli-release.browser.js",
    "project-creation.browser.js",
    "api-form.browser.js",
    "composer-quotes.browser.js",
    "page-read-recovery.browser.js",
];

const PROBE: &[u8] = br#"window.__startupTest={scenario:new URLSearchParams(location.search).get('case'),executed:[],errors:[],rejections:[],blockedScripts:[],visibilitySamples:[],titles:[],shellLoads:0,started:performance.now(),loadClipboard:null};
addEventListener('error',e=>{if(e.target===window)__startupTest.errors.push(e.error?.name||'Error');});
addEventListener('unhandledrejection',e=>{__startupTest.rejections.push(e.reason?.name||'Error');});
addEventListener('securitypolicyviolation',e=>{if(e.effectiveDirective.startsWith('script-src'))__startupTest.blockedScripts.push(e.blockedURI);});
addEventListener('load',()=>{__startupTest.loadClipboard=!!window.BridgeClipboard;});
new MutationObserver(records=>{for(const record of records)for(const node of record.addedNodes)if(node.tagName==='LINK'&&node.href&&new URL(node.href).pathname==='/style.css')__startupTest.shellLoads++;const title=document.getElementById('bootstrap-title');if(title&&!__startupTest.titles.includes(title.textContent))__startupTest.titles.push(title.textContent);if(document.getElementById('bootstrap-status')?.hidden)__startupTest.readyAt??=performance.now()-__startupTest.started;}).observe(document,{subtree:true,childList:true,characterData:true,attributes:true,attributeFilter:['hidden']});
function sample(){const root=document.getElementById('bootstrap-status');if(root){if(root.hidden){__startupTest.readyAt=performance.now()-__startupTest.started;return;}const style=getComputedStyle(root);__startupTest.visibilitySamples.push({at:performance.now()-__startupTest.started,visible:style.visibility!=='hidden',styled:style.position==='fixed'});}setTimeout(sample,25);}setTimeout(sample,25);"#;

#[derive(Clone, Debug, Serialize)]
struct FixtureState {
    case: String,
    requests: BTreeMap<String, u64>,
    writes: Vec<String>,
    subscriptions: Vec<Vec<Value>>,
}

impl Default for FixtureState {
    fn default() -> Self {
        Self {
            case: "success".to_owned(),
            requests: BTreeMap::new(),
            writes: Vec::new(),
            subscriptions: Vec::new(),
        }
    }
}

struct Shared {
    root: PathBuf,
    payloads: BTreeMap<String, ServedAsset>,
    visualize_shell: Vec<u8>,
    browser_checks: BTreeMap<String, PathBuf>,
    state: Mutex<FixtureState>,
}

impl Shared {
    fn load(root: &Path) -> Result<Self> {
        let web_dir = root.join("web");
        let mut assets = WebAssets::new(&web_dir)?;
        let mut payloads = BTreeMap::new();
        for path in assets.all_public_paths()? {
            if path == "/index.html" {
                continue;
            }
            payloads.insert(path.clone(), assets.served_asset(&path)?);
        }
        let visualize_shell = assets.visualize_shell_bytes()?;
        let mut browser_checks = BTreeMap::new();
        for name in BROWSER_CHECK_NAMES {
            browser_checks.insert(
                format!("/__browser/{name}"),
                root.join("tests/browser").join(name),
            );
        }
        Ok(Self {
            root: root.to_path_buf(),
            payloads,
            visualize_shell,
            browser_checks,
            state: Mutex::new(FixtureState::default()),
        })
    }
}

fn replace_first(haystack: &[u8], needle: &[u8], replacement: &[u8]) -> Vec<u8> {
    if let Some(pos) = haystack.windows(needle.len()).position(|w| w == needle) {
        let mut out = Vec::with_capacity(haystack.len() + replacement.len() - needle.len());
        out.extend_from_slice(&haystack[..pos]);
        out.extend_from_slice(replacement);
        out.extend_from_slice(&haystack[pos + needle.len()..]);
        out
    } else {
        haystack.to_vec()
    }
}

fn replace_all(haystack: &[u8], needle: &[u8], replacement: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(haystack.len());
    let mut i = 0;
    while i + needle.len() <= haystack.len() {
        if &haystack[i..i + needle.len()] == needle {
            out.extend_from_slice(replacement);
            i += needle.len();
        } else {
            out.push(haystack[i]);
            i += 1;
        }
    }
    out.extend_from_slice(&haystack[i..]);
    out
}

/// Strip `<link ...data-bridge-href...>` and `<script ...data-bridge-src...></script>` tags for `case=fast`.
fn strip_deferred_bridge_tags(source: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(source.len());
    let mut i = 0;
    while i < source.len() {
        if source[i..].starts_with(b"<link")
            && i + 5 < source.len()
            && !source[i + 5].is_ascii_alphanumeric()
            && let Some(rel_end) = source[i..].iter().position(|&b| b == b'>')
        {
            let tag = &source[i..=i + rel_end];
            if tag
                .windows(b"data-bridge-href".len())
                .any(|w| w == b"data-bridge-href")
            {
                i += rel_end + 1;
                continue;
            }
        }
        if source[i..].starts_with(b"<script")
            && i + 7 < source.len()
            && !source[i + 7].is_ascii_alphanumeric()
            && let Some(rel_open_end) = source[i..].iter().position(|&b| b == b'>')
        {
            let open_tag = &source[i..=i + rel_open_end];
            let after_open = i + rel_open_end + 1;
            if open_tag
                .windows(b"data-bridge-src".len())
                .any(|w| w == b"data-bridge-src")
                && source[after_open..].starts_with(b"</script>")
            {
                i = after_open + b"</script>".len();
                continue;
            }
        }
        out.push(source[i]);
        i += 1;
    }
    out
}

struct Reply {
    status: u16,
    mime: &'static str,
    cache_control: &'static str,
    policy: &'static str,
    body: Vec<u8>,
}

impl Reply {
    fn new(body: impl Into<Vec<u8>>, mime: &'static str) -> Self {
        Self {
            status: 200,
            mime,
            cache_control: "no-store",
            policy: DEFAULT_CSP,
            body: body.into(),
        }
    }

    fn with_status(mut self, status: u16) -> Self {
        self.status = status;
        self
    }

    fn with_cache(mut self, cache_control: &'static str) -> Self {
        self.cache_control = cache_control;
        self
    }

    fn with_policy(mut self, policy: &'static str) -> Self {
        self.policy = policy;
        self
    }
}

fn session_menu_api_response(path: &str) -> Value {
    let sid = "12345678-1234-4234-9234-123456789012";
    let clients: Vec<Value> = [
        ("codex", "Codex"),
        ("claude", "Claude"),
        ("deepseek", "DSH"),
    ]
    .into_iter()
    .map(|(provider, name)| {
        json!({
            "id": provider,
            "name": name,
            "enabled": true,
            "connected": true,
            "installed": true,
            "running": true,
            "configured": true,
            "selectable": true
        })
    })
    .collect();
    let provider = if path.starts_with("/api/desktop-sessions/") {
        path.split('/').nth(3).unwrap_or("codex")
    } else {
        "codex"
    };
    let display_name = match provider {
        "codex" => "Codex",
        "claude" => "Claude",
        "deepseek" => "DSH",
        other => other,
    };
    let rows: Vec<Value> = ["页面交互验证", "文档整理", "单元测试检查"]
        .into_iter()
        .enumerate()
        .map(|(i, title)| {
            let id = if provider == "codex" {
                format!("{}{i}", &sid[..sid.len() - 1])
            } else {
                format!("{provider}-synthetic-{i}")
            };
            let ts = 1_793_145_600_000_i64 - (i as i64) * 60_000;
            json!({
                "id": id,
                "host": "local",
                "title": format!("{display_name} · {title}"),
                "projectName": "示例项目",
                "projectKey": "synthetic",
                "cwd": "/synthetic/project",
                "recency": ts,
                "updatedAt": ts,
                "backend": "code",
                "runtime": "desktop",
                "access": {"source": "desktop"},
                "capabilities": {
                    "fork": true,
                    "archive": true,
                    "unarchive": true,
                    "rename": true,
                    "organization": matches!(provider, "codex" | "deepseek")
                },
                "bridgePinned": false
            })
        })
        .collect();

    if path == "/api/auth" {
        json!({
            "authenticated": true,
            "csrf": "synthetic",
            "draftIdentity": "synthetic",
            "updateTopics": UPDATE_TOPICS,
            "listCacheIdentity": "a".repeat(64),
            "computer": {"name": "菜单测试电脑"},
            "uiLanguage": "zh"
        })
    } else if path == "/api/clients" {
        json!({"clients": clients, "computer": "菜单测试电脑"})
    } else if path == "/api/sessions" || path.ends_with("/list") {
        json!({
            "sessions": rows,
            "complete": true,
            "connected": true,
            "remoteHosts": [],
            "availableSources": ["desktop"]
        })
    } else if path == "/api/accounts" || path.ends_with("/accounts") {
        json!({"accounts": [], "activeIds": []})
    } else if path == "/api/account" {
        json!({"visible": false})
    } else if path.ends_with("/organization") {
        json!({
            "projectId": null,
            "sectionId": null,
            "projects": [{"id": "p", "title": "示例项目"}],
            "sections": [{"id": "s", "title": "示例分区"}],
            "status": "confirmed",
            "scope": if provider == "claude" { "bridge" } else { "native" },
            "sectionScope": if provider == "codex" { "native" } else { "bridge" }
        })
    } else {
        json!({})
    }
}

async fn handle_request(shared: &Shared, req: &HttpRequest) -> Reply {
    if req.method == "POST" {
        if req.target == "/api/updates" {
            let parsed = serde_json::from_slice::<Value>(&req.body)
                .ok()
                .and_then(|v| parse_update_specs(&v).ok());
            return match parsed {
                Some(specs) => {
                    shared.state.lock().unwrap().subscriptions.push(specs);
                    Reply::new(b"{}".to_vec(), "application/json").with_status(404)
                }
                None => Reply::new(b"{}".to_vec(), "application/json").with_status(400),
            };
        }
        let case = {
            let mut st = shared.state.lock().unwrap();
            st.writes.push(req.path.clone());
            st.case.clone()
        };
        if req.target == "/api/pair" && case == "pair-unknown" {
            tokio::time::sleep(Duration::from_secs(35)).await;
        }
        return Reply::new(b"{}".to_vec(), "application/json").with_status(503);
    }

    if req.method != "GET" {
        return Reply::new(Vec::new(), "text/plain").with_status(405);
    }

    let path = req.path.as_str();
    if path == VISUALIZE_SHELL_PATH {
        return Reply::new(shared.visualize_shell.clone(), "text/html; charset=utf-8")
            .with_policy(VISUALIZE_SHELL_CSP);
    }
    if path == "/__fixture_health" {
        return Reply::new(
            br#"{"fixture":"cmb-browser-regression"}"#.to_vec(),
            "application/json",
        );
    }
    if let Some(file_path) = shared.browser_checks.get(path) {
        return match fs::read(file_path) {
            Ok(bytes) => Reply::new(bytes, "text/javascript; charset=utf-8"),
            Err(_) => Reply::new(Vec::new(), "text/plain").with_status(404),
        };
    }
    if path == "/__state" {
        let body = serde_json::to_vec(&*shared.state.lock().unwrap()).unwrap_or_default();
        return Reply::new(body, "application/json");
    }
    if path == "/__probe.js" {
        return Reply::new(PROBE.to_vec(), "text/javascript; charset=utf-8");
    }
    if path == "/__checks.js" {
        let bytes =
            fs::read(shared.root.join("tests/browser/bootstrap.browser.js")).unwrap_or_default();
        return Reply::new(bytes, "text/javascript; charset=utf-8");
    }
    if path == "/__ready.js" {
        return Reply::new(
            b"window.__startupTest.executed.push('/__ready.js');document.getElementById('login').hidden=false;BridgeBootstrap.ready();".to_vec(),
            "text/javascript; charset=utf-8",
        );
    }
    if path == "/__external-error.js" {
        let case = shared.state.lock().unwrap().case.clone();
        let script = match case.as_str() {
            "opaque-error" => {
                "dispatchEvent(new ErrorEvent(\"error\",{message:\"Script error.\"}));"
            }
            "external-runtime" => "throw new Error(\"synthetic injected error\");",
            "external-rejection" => "Promise.reject(new Error(\"synthetic injected rejection\"));",
            _ => "",
        };
        return Reply::new(script.as_bytes().to_vec(), "text/javascript; charset=utf-8");
    }

    let (attempt, case) = {
        let mut st = shared.state.lock().unwrap();
        if path == "/" {
            st.case = req
                .query_first("case")
                .unwrap_or_else(|| "success".to_owned());
            st.requests.clear();
            st.writes.clear();
            st.subscriptions.clear();
        }
        let count = st.requests.entry(path.to_owned()).or_insert(0);
        *count += 1;
        (*count, st.case.clone())
    };

    let fail = (case == "shell-once" && path == "/style.css" && attempt == 1)
        || (case == "shell-twice" && path == "/style.css" && attempt <= 2)
        || (case == "shell-fatal" && path == "/style.css")
        || (case == "css-once" && path == "/account.css" && attempt == 1)
        || (case == "js-twice" && path == "/i18n.js" && attempt <= 2)
        || (case == "js-fatal" && path == "/i18n.js")
        || (case == "eager-once" && path == "/message-actions.js" && attempt == 1)
        || (case == "bootstrap-missing" && path == "/bootstrap.js")
        || (case == "auth-once" && path == "/api/auth" && attempt == 1);
    if fail {
        return Reply::new(b"Temporary fixture failure".to_vec(), "text/html").with_status(503);
    }

    if case == "app-cached-failure"
        && path == "/app.js"
        && req
            .query_first("bridge_retry")
            .filter(|v| !v.is_empty())
            .is_none()
    {
        return Reply::new(b"Cached non-script response".to_vec(), "text/plain")
            .with_cache("public, max-age=300, immutable");
    }

    if case == "session-menu" && path.starts_with("/api/") {
        let val = session_menu_api_response(path);
        return Reply::new(
            serde_json::to_vec(&val).unwrap_or_default(),
            "application/json",
        );
    }

    if path == "/api/auth" {
        if case == "auth-hang" && attempt == 1 {
            tokio::time::sleep(Duration::from_secs(10)).await;
        }
        if case == "slow" {
            tokio::time::sleep(Duration::from_millis(800)).await;
        }
        return Reply::new(
            br#"{"authenticated":false,"passwordless":false}"#.to_vec(),
            "application/json",
        );
    }

    let Some(asset) = shared.payloads.get(path) else {
        return Reply::new(Vec::new(), "text/plain").with_status(404);
    };

    let mut body = asset.bytes.clone();
    if path == "/" {
        body = replace_first(
            &body,
            b"<head>",
            b"<head><script src=\"/__probe.js\"></script>",
        );
        if case == "external-script" {
            body = replace_all(
                &body,
                b"</body>",
                b"<script defer src=\"https://static.cloudflareinsights.com/beacon.min.js\"></script></body>",
            );
        }
        if matches!(
            case.as_str(),
            "opaque-error" | "external-runtime" | "external-rejection"
        ) {
            body = replace_all(
                &body,
                b"</body>",
                b"<script defer src=\"/__external-error.js\"></script></body>",
            );
        }
        if case == "fast" {
            body = strip_deferred_bridge_tags(&body);
            body = replace_all(
                &body,
                b"</body>",
                b"<script data-bridge-src=\"/__ready.js\"></script></body>",
            );
        }
    } else if path.ends_with(".js") {
        if case == "runtime" && path == "/i18n.js" {
            let mut prefixed =
                b"throw new ReferenceError(\"synthetic runtime failure\");\n".to_vec();
            prefixed.extend_from_slice(&body);
            body = prefixed;
        }
        let encoded_path = serde_json::to_string(path).unwrap_or_else(|_| "\"\"".to_owned());
        body.extend_from_slice(
            format!("\nwindow.__startupTest.executed.push({encoded_path});").as_bytes(),
        );
    }

    Reply::new(body, asset.content_type)
}

fn parse_args(args: impl IntoIterator<Item = String>) -> Result<u16> {
    let mut port = 0u16;
    let mut iter = args.into_iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                println!("Usage: bootstrap-fixture [--port PORT]");
                std::process::exit(0);
            }
            "--port" => {
                let raw = iter.next().context("missing value for --port")?;
                port = raw.parse().context("invalid --port")?;
            }
            _ if arg.starts_with("--port=") => {
                port = arg["--port=".len()..].parse().context("invalid --port")?;
            }
            other => bail!("unexpected argument: {other}"),
        }
    }
    Ok(port)
}

#[tokio::main]
async fn main() -> Result<()> {
    let port = parse_args(env::args().skip(1))?;
    let shared = Arc::new(Shared::load(&repo_root())?);
    let listener = TcpListener::bind(("127.0.0.1", port))
        .await
        .context("bind bootstrap-fixture")?;
    let local_port = listener.local_addr()?.port();
    println!("http://127.0.0.1:{local_port}");
    std::io::stdout().flush()?;

    loop {
        let (stream, _) = listener.accept().await?;
        let shared = Arc::clone(&shared);
        tokio::spawn(async move {
            let mut reader = BufReader::new(stream);
            while let Ok(Some(req)) = read_http_request(&mut reader).await {
                let close = req.connection_close();
                let reply = handle_request(&shared, &req).await;
                let headers = vec![
                    ("Content-Type".to_owned(), reply.mime.to_owned()),
                    ("X-Content-Type-Options".to_owned(), "nosniff".to_owned()),
                    ("Cache-Control".to_owned(), reply.cache_control.to_owned()),
                    (
                        "Content-Security-Policy".to_owned(),
                        reply.policy.to_owned(),
                    ),
                ];
                if write_http_response(reader.get_mut(), reply.status, &headers, &reply.body, close)
                    .await
                    .is_err()
                    || close
                {
                    break;
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fast_case_strips_deferred_bridge_tags_and_keeps_core_scripts() {
        let html = br#"<html><head><link rel="stylesheet" href="/style.css"><link rel="stylesheet" data-bridge-href="/account.css"></head><body><script src="/bootstrap.js"></script><script data-bridge-src="/app.js"></script></body></html>"#;
        let stripped = String::from_utf8(strip_deferred_bridge_tags(html)).unwrap();
        assert!(stripped.contains("/style.css"));
        assert!(stripped.contains("/bootstrap.js"));
        assert!(!stripped.contains("data-bridge-href"));
        assert!(!stripped.contains("data-bridge-src"));
    }

    #[tokio::test]
    async fn serves_production_assets_and_fault_injections() -> Result<()> {
        let shared = Shared::load(&repo_root())?;
        let mk_req = |target: &str| {
            let (path, q) = match target.split_once('?') {
                Some((p, q)) => (p.to_owned(), Some(q.to_owned())),
                None => (target.to_owned(), None),
            };
            HttpRequest {
                method: "GET".to_owned(),
                target: target.to_owned(),
                path,
                raw_query: q,
                headers: Vec::new(),
                body: Vec::new(),
            }
        };

        let health = handle_request(&shared, &mk_req("/__fixture_health")).await;
        assert_eq!(health.status, 200);
        assert_eq!(health.body, br#"{"fixture":"cmb-browser-regression"}"#);

        let root = handle_request(&shared, &mk_req("/?case=css-once")).await;
        assert_eq!(root.status, 200);
        assert!(String::from_utf8_lossy(&root.body).contains("/__probe.js"));

        let first_css = handle_request(&shared, &mk_req("/account.css")).await;
        assert_eq!(first_css.status, 503);
        let second_css = handle_request(&shared, &mk_req("/account.css")).await;
        assert_eq!(second_css.status, 200);

        let _ = handle_request(&shared, &mk_req("/?case=session-menu")).await;
        let auth = handle_request(&shared, &mk_req("/api/auth")).await;
        let auth_json: Value = serde_json::from_slice(&auth.body)?;
        assert_eq!(auth_json["authenticated"], true);
        Ok(())
    }
}
