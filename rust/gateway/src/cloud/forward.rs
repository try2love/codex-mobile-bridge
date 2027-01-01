use super::{Authority, Scope, WebRequest};
use crate::assets::{self, StaticCatalog};
use crate::auth::{LoginProof, RequestClient};
use anyhow::{Context, Result, bail, ensure};
use axum::{
    body::{Body, Bytes, to_bytes},
    extract::{
        ConnectInfo,
        ws::{Message, WebSocket},
    },
    http::Request,
    response::Response,
};
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashMap},
    net::SocketAddr,
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{sync::mpsc, task::JoinSet, time::timeout};
use tokio_util::sync::CancellationToken;
use tower::ServiceExt;
use uuid::Uuid;

const CHUNK: usize = 32768;
const LIMIT: usize = 20 * 1024 * 1024;
type Outbound = mpsc::Sender<Message>;

#[derive(Deserialize)]
struct Start {
    stream_id: u64,
    account_id: Uuid,
    session_id: Uuid,
    base: String,
    origin: String,
    method: String,
    path: String,
    length: usize,
    csrf: String,
    expires: u64,
    #[serde(default)]
    headers: BTreeMap<String, String>,
    #[serde(default)]
    content_type: String,
}

impl Start {
    fn validate(&self, scope: &Scope) -> Result<Duration> {
        ensure!(
            self.account_id == scope.authority.device.account_id
                && self.base == format!("/d/{}", scope.authority.device.id)
                && self.origin == scope.authority.web_origin
                && self.session_id == scope.session,
            "foreign Web scope"
        );
        ensure!(
            self.csrf.len() == 43
                && self
                    .csrf
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        );
        let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
        ensure!(self.expires > now && self.expires <= now + 13 * 3600);
        ensure!(
            self.length <= LIMIT
                && matches!(self.method.as_str(), "GET" | "HEAD" | "POST")
                && (self.method == "POST" || self.length == 0)
        );
        let uri = self.path.parse::<axum::http::Uri>()?;
        ensure!(
            uri.scheme().is_none()
                && uri.authority().is_none()
                && self.path.starts_with('/')
                && !self.path.starts_with("//")
                && !matches!(
                    uri.path(),
                    "/api/login"
                        | "/api/logout"
                        | "/api/pair"
                        | "/api/connection/prove"
                        | "/api/connection/routes"
                        | "/harness"
                )
                && !uri.path().starts_with("/harness/")
                && !self.path.contains(['#', '\\'])
                && self.content_type.len() <= 256
                && self.content_type.bytes().all(|b| (32..=126).contains(&b))
                && self.path.len() <= 8192
        );
        for (name, value) in &self.headers {
            ensure!(
                matches!(name.as_str(), "If-None-Match" | "Range" | "If-Range")
                    && value.len() <= 256
                    && value.bytes().all(|b| (32..=126).contains(&b))
            );
        }
        Ok(Duration::from_secs(self.expires - now))
    }
}

enum Input {
    Data(Bytes),
    End,
    Credit(u64),
}

async fn send(out: &Outbound, value: Value) -> Result<()> {
    out.send(Message::Text(value.to_string().into()))
        .await
        .context("Web output closed")
}

struct BrowserLogin {
    auth: Arc<crate::auth::Auth>,
    headers: axum::http::HeaderMap,
}

impl BrowserLogin {
    fn new(authority: &Authority, expires: u64, mobile: bool) -> Result<Self> {
        let service = &authority.service;
        ensure!(!service.local_management && !service.secure_transport());
        let mut headers = axum::http::HeaderMap::new();
        let (cookie, csrf) = service
            .auth
            .create_bound(
                &headers,
                service.profile.session_hours,
                std::net::Ipv4Addr::LOCALHOST.into(),
                if mobile {
                    LoginProof::CloudMobile { expires }
                } else {
                    LoginProof::CloudWeb { expires }
                },
                None,
            )
            .map_err(|_| anyhow::anyhow!("cloud login denied"))?;
        headers.insert("cookie", cookie.split(';').next().unwrap().parse()?);
        headers.insert("x-csrf-token", csrf.parse()?);
        Ok(Self {
            auth: service.auth.clone(),
            headers,
        })
    }
}

impl Drop for BrowserLogin {
    fn drop(&mut self) {
        let _ = self.auth.logout(&self.headers);
    }
}

pub(super) async fn serve(socket: WebSocket, scope: &Scope) -> Result<()> {
    let (sink, input) = socket.split();
    serve_parts(sink, input, scope).await
}
pub(super) async fn serve_parts<S, R>(mut sink: S, mut input: R, scope: &Scope) -> Result<()>
where
    S: futures_util::Sink<Message> + Unpin,
    S::Error: std::error::Error + Send + Sync + 'static,
    R: futures_util::Stream<Item = Result<Message, axum::Error>> + Unpin,
{
    let mut login: Option<BrowserLogin> = None;
    let mut watch: std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>> =
        Box::pin(std::future::pending());
    let (out, mut rx) = mpsc::channel::<Message>(16);
    let mut streams = HashMap::new();
    let mut tasks = JoinSet::new();
    let sender = async move {
        while let Some(msg) = rx.recv().await {
            timeout(Duration::from_secs(10), sink.send(msg)).await??;
        }
        Ok::<_, anyhow::Error>(())
    };
    tokio::pin!(sender);
    loop {
        let msg = tokio::select! {
            _ = &mut watch => break,
            result=&mut sender=>return result,
            result=tasks.join_next(),if !tasks.is_empty()=>{streams.remove(&result.unwrap()?);continue;},
            msg=input.next()=>match msg { Some(msg)=>msg?,None=>break },
        };
        let (id, frame) = match msg {
            Message::Binary(data) => {
                ensure!((10..=CHUNK + 9).contains(&data.len()) && data[0] == 1);
                (
                    u64::from_be_bytes(data[1..9].try_into()?),
                    Input::Data(data.slice(9..)),
                )
            }
            Message::Text(text) => {
                ensure!(text.len() <= 16384);
                let value: Value = serde_json::from_str(&text)?;
                if scope.mobile && value["kind"] == "ping" {
                    let id: Uuid = serde_json::from_value(value["id"].clone())?;
                    ensure!(!id.is_nil() && value["stream_id"] == 0);
                    send(&out, json!({"kind":"pong","stream_id":0,"id":id})).await?;
                    continue;
                }
                if value["kind"] == "close_session" {
                    // The account server also broadcasts revocations to other active peers.
                    let revoked: Uuid = serde_json::from_value(value["session_id"].clone())?;
                    if revoked == scope.session {
                        break;
                    }
                    continue;
                }
                let id = value["stream_id"].as_u64().context("missing stream id")?;
                ensure!((1..1 << 53).contains(&id));
                match value["kind"].as_str() {
                    Some("response_ack") if scope.mobile => continue,
                    Some("request") => {
                        ensure!(tasks.len() < 64 && !streams.contains_key(&id));
                        let req: Start = serde_json::from_value(value)?;
                        let expires = req.validate(scope)?;
                        let authority = scope.authority.clone();
                        if login.is_none() {
                            let current = BrowserLogin::new(&authority, req.expires, scope.mobile)?;
                            let headers = current.headers.clone();
                            let auth = current.auth.clone();
                            watch = Box::pin(async move {
                                let peer = RequestClient {
                                    address: std::net::Ipv4Addr::LOCALHOST.into(),
                                };
                                let _ = timeout(expires, auth.access_revoked(&headers, peer)).await;
                            });
                            login = Some(current);
                        }
                        let headers = login.as_ref().unwrap().headers.clone();
                        let slot = authority.streams.clone().try_acquire_owned()?;
                        let (tx, rx) = mpsc::channel(8);
                        let cancelled = CancellationToken::new();
                        streams.insert(id, (tx, cancelled.clone()));
                        let out = out.clone();
                        let mobile = scope.mobile;
                        tasks.spawn(async move {
                            let _slot = slot;
                            let result = tokio::select! {
                                biased;
                                _ = cancelled.cancelled() => return id,
                                result = timeout(expires, forward(req, authority, headers, rx, &out, mobile)) => result,
                            };
                            if !matches!(result, Ok(Ok(()))) {
                                let _ =
                                    send(&out, json!({"kind":"stream_error","stream_id":id})).await;
                            }
                            id
                        });
                        continue;
                    }
                    Some("cancel") => {
                        if let Some((_, cancelled)) = streams.get(&id) {
                            cancelled.cancel();
                        }
                        continue;
                    }
                    Some("request_end") => (id, Input::End),
                    Some("credit") => {
                        let count = value["count"].as_u64().context("missing credit")?;
                        ensure!((1..=4).contains(&count));
                        (id, Input::Credit(count))
                    }
                    _ => bail!("unknown Web control"),
                }
            }
            Message::Close(_) => break,
            _ => continue,
        };
        if let Some((tx, cancelled)) = streams.get(&id)
            && !cancelled.is_cancelled()
            && let Err(mpsc::error::TrySendError::Full(_)) = tx.try_send(frame)
        {
            bail!("Web stream overflow");
        }
    }
    tasks.shutdown().await;
    Ok(())
}

async fn receive(rx: &mut mpsc::Receiver<Input>) -> Result<Input> {
    timeout(Duration::from_secs(45), rx.recv())
        .await?
        .context("stream canceled")
}

async fn forward(
    req: Start,
    authority: Arc<Authority>,
    headers: axum::http::HeaderMap,
    mut rx: mpsc::Receiver<Input>,
    out: &Outbound,
    mobile: bool,
) -> Result<()> {
    let id = req.stream_id;
    let mut body = Vec::new();
    if req.length > 0 {
        send(out, json!({"stream_id":id,"kind":"credit","count":4})).await?;
    }
    loop {
        match receive(&mut rx).await? {
            Input::Data(data) if data.len() + body.len() <= req.length => {
                body.extend_from_slice(&data);
                if body.len() < req.length {
                    send(out, json!({"stream_id":id,"kind":"credit","count":1})).await?;
                }
            }
            Input::End if body.len() == req.length => break,
            _ => bail!("invalid body"),
        }
    }
    let path = req.path.split('?').next().unwrap();
    let adapted = !mobile
        && (matches!(
            path,
            "/" | "/api/auth"
                | assets::MERMAID_SHELL_PATH
                | assets::HTML_PREVIEW_SHELL_PATH
                | assets::VISUALIZE_SHELL_PATH
        ) || StaticCatalog::embedded().contains_public_asset(path));
    let local = &authority.service.origin;
    let host = local
        .strip_prefix("http://")
        .context("missing internal origin")?;
    let mut request = Request::builder()
        .method(req.method.as_str())
        .uri(&req.path)
        .header("host", host)
        .header("origin", local)
        .header("cookie", &headers["cookie"])
        .header("x-csrf-token", &headers["x-csrf-token"])
        .header("content-length", body.len());
    if !req.content_type.is_empty() {
        request = request.header("content-type", &req.content_type);
    }
    if !adapted {
        for (k, v) in &req.headers {
            request = request.header(k, v);
        }
    }
    let mut request = request.body(Body::from(body))?;
    request
        .extensions_mut()
        .insert(ConnectInfo("127.0.0.1:50000".parse::<SocketAddr>()?));
    if mobile {
        request.extensions_mut().insert(super::MobileRequest(()));
    } else {
        request.extensions_mut().insert(WebRequest(()));
    }
    ensure!(
        !authority.generation.is_cancelled()
            && authority.service.auth.session(request.headers()).is_some()
    );
    let response = authority.router.clone().oneshot(request).await?;
    reply(response, &req, local, adapted, &mut rx, out).await
}

async fn reply(
    response: Response,
    req: &Start,
    local: &str,
    adapted: bool,
    rx: &mut mpsc::Receiver<Input>,
    out: &Outbound,
) -> Result<()> {
    let id = req.stream_id;
    let status = response.status().as_u16();
    ensure!(!(300..400).contains(&status) || status == 304);
    let mut headers = BTreeMap::new();
    for name in [
        "Content-Type",
        "Content-Length",
        "Content-Disposition",
        "ETag",
        "Cache-Control",
        "Content-Range",
        "Accept-Ranges",
        "Content-Security-Policy",
        "X-Frame-Options",
    ] {
        if let Some(v) = response.headers().get(name) {
            headers.insert(name, v.to_str()?.to_string());
        }
    }
    let mut body = response.into_body();
    if adapted && status == 200 && req.method != "HEAD" {
        let bytes = adapt(
            req,
            local,
            to_bytes(body, LIMIT).await?.to_vec(),
            &mut headers,
        )?;
        headers.insert("Content-Length", bytes.len().to_string());
        if headers.contains_key("ETag") {
            headers.insert(
                "ETag",
                format!("\"{:.24}\"", hex::encode(Sha256::digest(&bytes))),
            );
        }
        body = Body::from(bytes);
    }
    send(
        out,
        json!({"kind":"response_start","stream_id":id,"status":status,"headers":headers}),
    )
    .await?;
    let events = headers
        .get("Content-Type")
        .is_some_and(|s| s.starts_with("text/event-stream"));
    let mut credits = 0;
    let mut transferred = 0;
    let mut stream = body.into_data_stream();
    while let Some(bytes) = stream.next().await {
        let bytes = bytes?;
        transferred += bytes.len();
        ensure!(events || transferred <= LIMIT);
        for chunk in bytes.chunks(CHUNK) {
            if credits == 0 {
                let Input::Credit(n) = receive(rx).await? else {
                    bail!("missing credit")
                };
                credits = n;
            }
            credits -= 1;
            let mut frame = Vec::with_capacity(chunk.len() + 9);
            frame.push(1);
            frame.extend_from_slice(&id.to_be_bytes());
            frame.extend_from_slice(chunk);
            out.send(Message::Binary(frame.into())).await?;
        }
    }
    send(out, json!({"kind":"response_end","stream_id":id})).await
}

fn adapt(
    req: &Start,
    local: &str,
    body: Vec<u8>,
    headers: &mut BTreeMap<&str, String>,
) -> Result<Vec<u8>> {
    let path = req.path.split('?').next().unwrap();
    let base = &req.base;
    let catalog = StaticCatalog::embedded();
    let scoped = |url: &[u8]| {
        if url.starts_with(b"/") && !url.starts_with(b"//") {
            [base.as_bytes(), url].concat()
        } else {
            url.to_vec()
        }
    };
    let mime = headers
        .get("Content-Type")
        .map(String::as_str)
        .unwrap_or_default();
    let result = match path {
        "/api/auth" => {
            let mut data: Value = serde_json::from_slice(&body)?;
            ensure!(data["authenticated"] == true);
            data["csrf"] = json!(req.csrf);
            data["connection"] = json!({"mode":"cloud"});
            data.as_object_mut().unwrap().remove("harnessWeb");
            data["passwordless"] = json!(true);
            data.as_object_mut().unwrap().remove("cookieName");
            let scoped_key = |key: &str| {
                format!(
                    "{}:{base}:{}",
                    req.account_id,
                    data[key].as_str().unwrap_or_default()
                )
            };
            let list = Sha256::digest(scoped_key("listCacheIdentity"));
            data["draftIdentity"] = json!(scoped_key("draftIdentity"));
            data["listCacheIdentity"] = json!(hex::encode(list));
            serde_json::to_vec(&data)?
        }
        "/manifest.webmanifest" | "/manifest-dark.webmanifest" => {
            let mut data: Value = serde_json::from_slice(&body)?;
            for key in ["scope", "id", "start_url"] {
                data[key] = json!(format!("{base}/"));
            }
            for icon in data["icons"].as_array_mut().context("missing icons")? {
                let url = icon["src"].as_str().context("missing icon URL")?;
                icon["src"] = json!(String::from_utf8(scoped(url.as_bytes()))?);
            }
            serde_json::to_vec(&data)?
        }
        assets::MERMAID_SHELL_PATH => {
            let nonce = assets::generate_style_nonce();
            let mut html = String::from_utf8(body)?;
            for relative in ["vendor/mermaid/mermaid.min.js", "mermaid-render-frame.js"] {
                let script = catalog
                    .get(&format!("/{relative}"))
                    .context("missing renderer")?;
                let text = std::str::from_utf8(&script.bytes)?;
                ensure!(!text.to_ascii_lowercase().contains("</script"));
                let original = format!("<script src=\"{relative}?v={}\"></script>", script.digest);
                ensure!(html.matches(&original).count() == 1);
                html = html.replace(
                    &original,
                    &format!("<script nonce=\"{nonce}\">{text}</script>"),
                );
            }
            headers.insert(
                "Content-Security-Policy",
                assets::mermaid_shell_csp(&format!("'nonce-{nonce}'")),
            );
            html.into_bytes()
        }
        "/" => {
            let html = String::from_utf8(assets::rewrite_html_bytes(&body, scoped))?;
            let version = catalog
                .current_version("/cloud-web.js")
                .context("missing Web host")?;
            let tag = format!(
                "<head><script src=\"{base}/cloud-web.js?v={version}\" data-base=\"{base}\" data-account=\"{}\"></script>",
                req.account_id
            );
            ensure!(html.contains("<head>"));
            html.replacen("<head>", &tag, 1).into_bytes()
        }
        _ if mime.starts_with("text/css") => assets::rewrite_css_bytes(&body, scoped),
        _ if mime.starts_with("text/html") => assets::rewrite_html_bytes(&body, scoped),
        _ => body,
    };
    if let Some(policy) = headers.get_mut("Content-Security-Policy") {
        *policy = policy.replace(local, &format!("{}{base}", req.origin));
    }
    Ok(result)
}
