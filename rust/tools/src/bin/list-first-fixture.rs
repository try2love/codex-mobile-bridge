//! Isolated real-page startup fixture. No real gateway, credentials or model calls.
use bridge_tools::{browser_fixtures::http_common, web_assets};

use anyhow::{Context, Result, bail};
use http_common::{HttpRequest, gzip_encode, read_http_request, repo_root, write_http_response};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    env,
    io::Write,
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{io::BufReader, net::TcpListener};
use web_assets::{ServedAsset, WebAssets};

const SID: &str = "12345678-1234-4234-9234-123456789012";
const CSP: &str = "default-src 'self'; script-src 'self'; style-src 'self'; style-src-attr 'unsafe-inline'; img-src 'self' data:; font-src 'self'";
const PROBE: &[u8] = br#"window.__listProbe={events:[],errors:[]};
addEventListener('error',e=>{if(e.target===window)__listProbe.errors.push(e.message)});
new MutationObserver(()=>{const n=document.querySelector('#sessions .session strong');const status=document.getElementById('bootstrap-status');const stamp=(status?.hidden?'ready':'pending')+'|'+(n?.textContent||'');if(__listProbe.events.at(-1)?.stamp!==stamp)__listProbe.events.push({stamp,ms:Math.round(performance.now())});}).observe(document,{childList:true,subtree:true,attributes:true,attributeFilter:['hidden']});"#;

#[derive(Clone, Debug, Serialize)]
struct ListFirstState {
    case: String,
    requests: BTreeMap<String, u64>,
    writes: Vec<String>,
}

impl Default for ListFirstState {
    fn default() -> Self {
        Self {
            case: "first".to_owned(),
            requests: BTreeMap::new(),
            writes: Vec::new(),
        }
    }
}

struct Shared {
    payloads: BTreeMap<String, ServedAsset>,
    state: Mutex<ListFirstState>,
}

impl Shared {
    fn load(root: &Path) -> Result<Self> {
        let mut assets = WebAssets::new(&root.join("web"))?;
        let mut payloads = BTreeMap::new();
        for path in assets.all_public_paths()? {
            if path == "/index.html" {
                continue;
            }
            payloads.insert(path.clone(), assets.served_asset(&path)?);
        }
        Ok(Self {
            payloads,
            state: Mutex::new(ListFirstState::default()),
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

struct Reply {
    status: u16,
    mime: &'static str,
    cache: bool,
    body: Vec<u8>,
}

impl Reply {
    fn json(val: Value, status: u16) -> Self {
        Self {
            status,
            mime: "application/json",
            cache: false,
            body: serde_json::to_vec(&val).unwrap_or_else(|_| b"{}".to_vec()),
        }
    }
}

async fn handle_request(shared: &Shared, req: &HttpRequest) -> Reply {
    if req.method == "POST" {
        shared.state.lock().unwrap().writes.push(req.path.clone());
        if req.target == "/api/activity" {
            return Reply::json(json!({"sessions": []}), 200);
        }
        return Reply::json(json!({"error": "No writes allowed in this fixture"}), 405);
    }

    if req.method != "GET" {
        return Reply::json(json!({}), 405);
    }
    let path = req.path.as_str();
    let case = {
        let mut st = shared.state.lock().unwrap();
        if path == "/" {
            st.case = req
                .query_first("case")
                .unwrap_or_else(|| "first".to_owned());
            st.requests.clear();
            st.writes.clear();
        }
        *st.requests.entry(path.to_owned()).or_insert(0) += 1;
        st.case.clone()
    };

    if path == "/__probe.js" {
        return Reply {
            status: 200,
            mime: "text/javascript",
            cache: false,
            body: PROBE.to_vec(),
        };
    }
    if path == "/__state" {
        let val =
            serde_json::to_value(&*shared.state.lock().unwrap()).unwrap_or_else(|_| json!({}));
        return Reply::json(val, 200);
    }
    if path == "/api/auth" {
        let ident = if case == "identity" { "b" } else { "a" }.repeat(64);
        return Reply::json(
            json!({
                "authenticated": true,
                "csrf": "synthetic",
                "draftIdentity": "synthetic",
                "listCacheIdentity": ident,
                "computer": {"name": "Startup fixture"},
                "uiLanguage": "zh"
            }),
            200,
        );
    }
    if path == "/api/clients" {
        if case == "cached" {
            tokio::time::sleep(Duration::from_secs(5)).await;
        }
        return Reply::json(
            json!({
                "clients": [{
                    "id": "codex",
                    "name": "Codex",
                    "enabled": true,
                    "connected": true,
                    "installed": true,
                    "running": true,
                    "configured": true,
                    "selectable": true
                }]
            }),
            200,
        );
    }
    if path == "/api/sessions" {
        if matches!(case.as_str(), "cached" | "identity") {
            tokio::time::sleep(Duration::from_secs(5)).await;
        }
        let title = if case != "cached" {
            "Cached chat"
        } else {
            "Fresh chat"
        };
        return Reply::json(
            json!({
                "sessions": [{
                    "id": SID,
                    "host": "local",
                    "title": title,
                    "projectName": "Synthetic",
                    "projectKey": "test",
                    "cwd": "/synthetic",
                    "recency": 1_000_000,
                    "access": {"source": "desktop"}
                }],
                "complete": true,
                "remoteHosts": [],
                "availableSources": ["desktop"]
            }),
            200,
        );
    }
    if path == "/api/accounts" {
        return Reply::json(json!({"accounts": [], "activeIds": []}), 200);
    }
    if path == "/api/account" {
        return Reply::json(json!({"visible": false}), 200);
    }
    if path.starts_with("/api/") {
        return Reply::json(json!({}), 200);
    }
    if case == "blocked"
        && ["katex", "xterm", "source-view", "pdf-preview"]
            .iter()
            .any(|s| path.contains(s))
    {
        return Reply::json(json!({}), 503);
    }
    let Some(asset) = shared.payloads.get(path) else {
        return Reply::json(json!({}), 404);
    };
    if case == "slow" && path.ends_with(".js") {
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
    let body = if path == "/" {
        replace_first(
            &asset.bytes,
            b"<head>",
            b"<head><script src=\"/__probe.js\"></script>",
        )
    } else {
        asset.bytes.clone()
    };
    let cache = !matches!(path, "/" | "/index.html") && req.target.contains("v=");
    Reply {
        status: 200,
        mime: asset.content_type,
        cache,
        body,
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    if let Some(arg) = env::args().nth(1) {
        if matches!(arg.as_str(), "-h" | "--help") {
            println!("Usage: list-first-fixture");
            return Ok(());
        }
        bail!("unexpected argument: {arg}");
    }

    let shared = Arc::new(Shared::load(&repo_root())?);
    let listener = TcpListener::bind(("127.0.0.1", 0))
        .await
        .context("bind list-first-fixture")?;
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
                let compressed = gzip_encode(&reply.body);
                let cache_control = if reply.cache {
                    "public, max-age=31536000, immutable"
                } else {
                    "no-store"
                };
                let headers = vec![
                    ("Content-Type".to_owned(), reply.mime.to_owned()),
                    ("Content-Encoding".to_owned(), "gzip".to_owned()),
                    ("Cache-Control".to_owned(), cache_control.to_owned()),
                    ("Content-Security-Policy".to_owned(), CSP.to_owned()),
                ];
                if write_http_response(reader.get_mut(), reply.status, &headers, &compressed, close)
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

    #[tokio::test]
    async fn serves_gzip_versioned_assets_and_rejects_writes() -> Result<()> {
        let shared = Shared::load(&repo_root())?;
        let get_root = HttpRequest {
            method: "GET".to_owned(),
            target: "/?case=blocked".to_owned(),
            path: "/".to_owned(),
            raw_query: Some("case=blocked".to_owned()),
            headers: Vec::new(),
            body: Vec::new(),
        };
        let reply = handle_request(&shared, &get_root).await;
        assert_eq!(reply.status, 200);
        assert!(String::from_utf8_lossy(&reply.body).contains("/__probe.js"));

        let blocked = HttpRequest {
            path: "/vendor/katex/katex.min.js".to_owned(),
            target: "/vendor/katex/katex.min.js?v=123".to_owned(),
            ..get_root.clone()
        };
        assert_eq!(handle_request(&shared, &blocked).await.status, 503);

        let write = HttpRequest {
            method: "POST".to_owned(),
            path: "/api/send".to_owned(),
            target: "/api/send".to_owned(),
            raw_query: None,
            ..get_root
        };
        assert_eq!(handle_request(&shared, &write).await.status, 405);
        Ok(())
    }
}
