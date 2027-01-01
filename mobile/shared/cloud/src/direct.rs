//! A native-only device key and per-view loopback capability. Credentials and
//! the private LAN anchor never enter JavaScript or the system trust store.
use super::{
    Profiles, field, local_state::Store, origin::exact_origin,
    web::{self, Body, bytes, failure},
};
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD}};
use bytes::Bytes;
use futures_util::{StreamExt, TryStreamExt};
use http_body_util::{BodyExt, Limited, StreamBody};
use hyper::{
    Method, Request, Response, body::{Frame, Incoming}, server::conn::http1, service::service_fn,
};
use hyper_util::rt::TokioIo;
use reqwest::{Certificate, Client};
use ring::{
    hmac,
    rand::{SecureRandom, SystemRandom},
    signature::{ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair, KeyPair},
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap, convert::Infallible,
    sync::{Arc, OnceLock}, time::{Duration, Instant},
};
use tokio::sync::{Mutex, OnceCell};
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

const LEGACY_COOKIE: &str = "codex_mobile_session";

fn digest(value: impl AsRef<[u8]>) -> String {
    format!("{:x}", Sha256::digest(value))
}

fn hex(value: &str, n: usize) -> bool {
    value.len() == n && value.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

fn token(value: &str) -> bool {
    value.strip_prefix("cmbroute1_").is_some_and(|v| hex(v, 64))
        || (value.len() == 43
            && value.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'))
}

fn scoped_name(name: &str) -> bool {
    name.strip_prefix("codex_mobile_session_").is_some_and(|v| hex(v, 24))
}

fn valid_cookie(cookie: &str) -> bool {
    cookie.split_once('=').is_some_and(|(name, value)| {
        (name == LEGACY_COOKIE || scoped_name(name)) && token(value)
    })
}

fn key(store: &mut Profiles, save: &impl Fn(&Profiles) -> Result<()>) -> Result<EcdsaKeyPair> {
    let rng = SystemRandom::new();
    if store.device_signer.is_empty() {
        let key = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &rng)
            .map_err(|_| anyhow::anyhow!("无法创建设备密钥"))?;
        store.device_signer = STANDARD.encode(key.as_ref());
        save(store)?;
    }
    let material = Zeroizing::new(STANDARD.decode(&store.device_signer)?);
    EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &material, &rng)
        .map_err(|_| anyhow::anyhow!("设备密钥不可用"))
}

fn lan_address(url: &url::Url) -> bool {
    matches!(url.host(), Some(url::Host::Ipv4(ip)) if ip.is_private())
}

fn canonical_origin(address: &str) -> Result<String> {
    let mut url = exact_origin(address)?;
    if url.scheme() == "http" {
        ensure!(lan_address(&url), "请使用 HTTPS 地址");
        url.set_scheme("https").map_err(|_| anyhow::anyhow!("地址不可用"))?;
    }
    Ok(url.origin().ascii_serialization())
}

fn client() -> reqwest::ClientBuilder {
    Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(6))
        .pool_idle_timeout(Duration::from_secs(30))
}

async fn metadata(mut response: reqwest::Response) -> Result<Value> {
    ensure!(response.status().is_success(), "请检查网关地址或重新扫描电脑上的二维码");
    let mut data = Vec::new();
    while let Some(part) = response.chunk().await? {
        ensure!(data.len() + part.len() <= 65536, "网关身份信息过长");
        data.extend_from_slice(&part);
    }
    Ok(serde_json::from_slice(&data)?)
}

fn verify_anchor(value: &Value, origin: &str, challenge: &str, secret: &str) -> Result<Certificate> {
    let raw = STANDARD.decode(field(value, "certificate")?)?;
    let proof = field(value, "proof")?;
    ensure!(hex(proof, 64), "网关证书验证失败");
    let bytes = (0..64).step_by(2)
        .map(|n| u8::from_str_radix(&proof[n..n + 2], 16))
        .collect::<Result<Vec<_>, _>>()?;
    let mac = hmac::Key::new(hmac::HMAC_SHA256, secret.as_bytes());
    let message = format!("cmb-lan-v1\n{origin}\n{challenge}\n{}", digest(&raw));
    hmac::verify(&mac, message.as_bytes(), &bytes)
        .map_err(|_| anyhow::anyhow!("网关证书验证失败"))?;
    Ok(Certificate::from_der(&raw)?)
}

async fn identity(origin: &str, secret: &str) -> Result<Certificate> {
    let mut url = exact_origin(origin)?;
    ensure!(lan_address(&url) && hex(secret, 64), "请使用电脑上的配对码");
    let mut nonce = [0u8; 32];
    SystemRandom::new().fill(&mut nonce).map_err(|_| anyhow::anyhow!("无法验证网关"))?;
    let challenge = digest(nonce);
    url.set_scheme("http").map_err(|_| anyhow::anyhow!("无效地址"))?;
    url.set_path("/api/connection/certificate");
    url.query_pairs_mut().append_pair("id", &digest(secret)).append_pair("challenge", &challenge);
    // An isolated, cookieless client fetches only a public trust anchor. No
    // authenticated request is constructed until its origin-bound proof passes.
    let response = client().build()?.get(url).timeout(Duration::from_secs(6)).send().await?;
    verify_anchor(&metadata(response).await?, origin, &challenge, secret)
}

#[derive(Clone)]
struct Epoch {
    instance: String,
    clock: u64,
    received: Instant,
    name: String,
}

impl Epoch {
    async fn load(client: &Client, origin: &str) -> Result<Self> {
        let response = client.get(format!("{origin}/api/auth"))
            .timeout(Duration::from_secs(7)).send().await?;
        let data = metadata(response).await?;
        let challenge = &data["deviceProof"];
        let instance = field(challenge, "instance")?;
        let name = field(&data, "cookieName")?;
        ensure!(
            challenge["version"] == 1 && hex(instance, 32) && scoped_name(name),
            "请先更新电脑网关再连接"
        );
        Ok(Self {
            instance: instance.to_owned(),
            clock: challenge["clock"].as_u64().context("网关时间不可用")?,
            received: Instant::now(),
            name: name.to_owned(),
        })
    }

    fn now(&self) -> Result<u64> {
        self.clock.checked_add(self.received.elapsed().as_secs()).context("网关时间不可用")
    }

    // Mobile and gateway monotonic clocks can pause independently during sleep.
    fn stale(&self, response: &reqwest::Response) -> Result<bool> {
        let headers = response.headers();
        let now = self.now()?;
        let clock = headers.get("X-CMB-Clock")
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.parse::<u64>().ok());
        Ok(headers.get("X-CMB-Instance").is_some_and(|id| id != &self.instance)
            || clock.is_some_and(|stamp| stamp.abs_diff(now) > 30))
    }

    fn proof(&self, key: &EcdsaKeyPair, origin: &str, method: &Method, path: &str) -> Result<String> {
        let rng = SystemRandom::new();
        let mut random = [0u8; 16];
        rng.fill(&mut random).map_err(|_| anyhow::anyhow!("设备验证失败"))?;
        let nonce = URL_SAFE_NO_PAD.encode(random);
        let stamp = self.now()?;
        let message = format!(
            "cmb-device-v1\n{}\n{origin}\n{method}\n{path}\n{stamp}\n{nonce}", self.instance
        );
        let signature = key.sign(&rng, message.as_bytes())
            .map_err(|_| anyhow::anyhow!("设备验证失败"))?;
        Ok(format!(
            "v1.{}.{stamp}.{nonce}.{}",
            URL_SAFE_NO_PAD.encode(key.public_key().as_ref()),
            URL_SAFE_NO_PAD.encode(signature.as_ref())
        ))
    }
}

struct Upstream {
    client: Client,
    epoch: Mutex<Epoch>,
}

struct Verified {
    fingerprint: String,
    certificate: Option<String>,
    draft_identity: String,
}

// Port, hostname and network can all change between visits. Open local data
// only after /api/auth supplies the stable gateway and account namespace.
struct ViewStorage {
    root: String,
    active: Mutex<Option<(String, Store)>>,
}

impl ViewStorage {
    async fn access(&self, identity: &str, change: Option<Bytes>) -> Result<Value> {
        ensure!(hex(identity, 64), "Invalid draft identity");
        let mut active = self.active.lock().await;
        if active.as_ref().is_none_or(|(id, _)| id != identity) {
            let store = Store::scoped(&self.root, "direct", identity)?;
            *active = Some((identity.to_owned(), store));
        }
        let (_, store) = active.as_ref().context("Draft storage unavailable")?;
        match change {
            Some(body) => store.apply(&body),
            None => store.snapshot(),
        }
    }
}

type Registry = BTreeMap<String, Arc<Route>>;

struct Route {
    origin: String,
    verifier: Zeroizing<String>,
    key: EcdsaKeyPair,
    anchor: Option<String>,
    authorized: Mutex<Option<Verified>>,
    created: Instant,
    session: Mutex<Zeroizing<String>>,
    drafts: Option<ViewStorage>,
    upstream: OnceCell<Upstream>,
    // Candidates are created by the native controller. The document can use
    // only a nonce enrolled beneath this view, never nominate an upstream.
    peers: Mutex<Registry>,
    staged: bool,
    address: String,
    capability: String,
    stop: CancellationToken,
}

impl Route {
    async fn connect(&self) -> Result<&Upstream> {
        self.upstream.get_or_try_init(|| async {
            let mut builder = client().https_only(true);
            if lan_address(&exact_origin(&self.origin)?) {
                // A saved private CA takes priority over all bootstrap material.
                if let Some(pin) = &self.anchor {
                    let certificate = Certificate::from_der(&STANDARD.decode(pin)?)?;
                    builder = builder.tls_certs_only([certificate]);
                } else if !self.verifier.is_empty() {
                    let certificate = identity(&self.origin, &self.verifier).await?;
                    builder = builder.tls_certs_only([certificate]);
                }
            }
            let client = builder.build()?;
            let epoch = Epoch::load(&client, &self.origin).await?;
            Ok(Upstream { client, epoch: Mutex::new(epoch) })
        }).await
    }

    fn base(&self) -> String {
        format!("http://{}/d/{}", self.address, self.capability)
    }

    async fn verified_cookie(
        &self, store: &mut Profiles, save: &impl Fn(&Profiles) -> Result<()>,
    ) -> Result<Value> {
        let cookie = self.session.lock().await;
        let authorized = self.authorized.lock().await;
        let verified = authorized.as_ref().context("请先验证设备")?;
        ensure!(
            valid_cookie(&cookie) && digest(cookie.as_bytes()) == verified.fingerprint,
            "登录已变化"
        );
        let name = cookie.split_once('=').context("无效的登录信息")?.0;
        if let Some(certificate) = &verified.certificate {
            let previous = store.lan_anchors.get(name);
            ensure!(
                previous.is_none_or(|old| old == certificate) || self.anchor.is_none(),
                "电脑身份已变化，请在电脑上重新配对"
            );
            if previous != Some(certificate) {
                store.lan_anchors.insert(name.to_owned(), certificate.clone());
                save(store)?;
            }
        }
        Ok(json!({"cookie":cookie.as_str()}))
    }

    async fn record_auth(&self, auth: &Value, cookie: &str, name: &str) -> Result<()> {
        let current = self.session.lock().await;
        let mut verified = None;
        if auth["authenticated"] == true && auth["cookieName"] == name && !cookie.is_empty()
            && current.starts_with(&format!("{name}="))
            && cookie.split_once('=').map(|v| v.1) == current.split_once('=').map(|v| v.1)
        {
            let certificate = auth["mobileRoutes"]["lanCertificate"].as_str();
            if let Some(raw) = certificate {
                Certificate::from_der(&STANDARD.decode(raw)?)?;
            }
            verified = Some(Verified {
                fingerprint: digest(current.as_bytes()),
                certificate: certificate.map(str::to_owned),
                draft_identity: field(auth, "draftIdentity")?.to_owned(),
            });
        }
        *self.authorized.lock().await = verified;
        Ok(())
    }

    async fn update_cookie(&self, cookie: &str, raw: &str, name: &str, path: &str) {
        let mut current = self.session.lock().await;
        if current.as_str() != cookie {
            return; // A different login has already taken effect.
        }
        let value = raw.split(';').next().unwrap_or("");
        if path == "/api/logout" {
            current.clear();
        } else if valid_cookie(value) && value.starts_with(&format!("{name}=")) {
            *current = Zeroizing::new(value.to_owned());
        }
        if current.as_str() != cookie {
            *self.authorized.lock().await = None;
        }
    }
}

fn routes() -> &'static Mutex<Registry> {
    static ACTIVE: OnceLock<Mutex<Registry>> = OnceLock::new();
    ACTIVE.get_or_init(|| Mutex::new(BTreeMap::new()))
}

#[cfg(feature = "speech-packs")]
pub(crate) async fn voice_view(grant: &str) -> Option<(String, CancellationToken)> {
    let registry = routes().lock().await;
    let route = registry.values().find(|view| view.drafts.is_some() && view.capability == grant)?;
    Some((format!("http://{}", route.address), route.stop.clone()))
}

pub(super) async fn action(
    input: &Value, store: &mut Profiles, save: &(impl Fn(&Profiles) -> Result<()> + Sync),
) -> Result<Value> {
    let op = field(input, "op")?;
    let mut registry = routes().lock().await;
    if op == "directClose" {
        if let Some(route) = registry.remove(field(input, "base")?) {
            route.stop.cancel();
        }
        return Ok(json!({}));
    }
    let origin = canonical_origin(field(input, "origin")?)?;
    if op == "directCookie" {
        let route = registry.get(field(input, "base")?).context("当前页面已关闭")?;
        ensure!(route.drafts.is_some(), "当前电脑已变化");
        let selected = if route.origin == origin {
            route.clone()
        } else {
            route.peers.lock().await.values().find(|peer| peer.origin == origin)
                .context("当前电脑已变化")?.clone()
        };
        return selected.verified_cookie(store, save).await;
    }

    let view = op == "directOpen";
    let cookie = input["cookie"].as_str().unwrap_or("");
    ensure!(cookie.is_empty() || valid_cookie(cookie), "登录信息无效");
    let secret = input["secret"].as_str()
        .or_else(|| cookie.split_once('=').map(|v| v.1)).unwrap_or("");
    let verifier = if !secret.is_empty() {
        ensure!(token(secret), "配对信息无效");
        digest(secret)
    } else {
        let key = input["verifier"].as_str().unwrap_or("");
        ensure!(key.is_empty() || hex(key, 64), "配对信息无效");
        key.to_owned()
    };
    let anchor = cookie.split_once('=').and_then(|(name, _)| store.lan_anchors.get(name)).cloned();
    let staged = op == "directStage";
    if !view && !staged {
        if let Some((base, _)) = registry.iter().find(|(_, route)| {
            route.drafts.is_none() && route.origin == origin
                && route.anchor == anchor && route.verifier.as_str() == verifier
        }) {
            return Ok(json!({"base":base}));
        }
    }

    let make_route = |address, capability, stop| -> Result<Arc<Route>> {
        let drafts = if view {
            Some(ViewStorage {
                root: field(input, "stateRoot")?.to_owned(),
                active: Mutex::new(None),
            })
        } else {
            None
        };
        Ok(Arc::new(Route {
            drafts, origin, key: key(store, save)?, verifier: Zeroizing::new(verifier),
            anchor, authorized: Mutex::new(None), created: Instant::now(),
            session: Mutex::new(Zeroizing::new(if view || staged { cookie.to_owned() } else { String::new() })),
            upstream: OnceCell::new(), staged, peers: Mutex::new(BTreeMap::new()),
            address, capability, stop,
        }))
    };
    if staged {
        let parent = registry.get(field(input, "base")?).context("当前页面已关闭")?;
        let nonce = field(input, "nonce")?;
        ensure!(
            parent.drafts.is_some() && !cookie.is_empty() && (16..=80).contains(&nonce.len())
                && nonce.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'),
            "无效的切换请求"
        );
        let peer = make_route(parent.address.clone(), parent.capability.clone(), parent.stop.clone())?;
        let mut peers = parent.peers.lock().await;
        ensure!(!peers.contains_key(nonce), "连接已变化");
        peers.retain(|_, old| old.origin != peer.origin);
        ensure!(peers.len() < 32, "连接已变化");
        peers.insert(nonce.to_owned(), peer);
        return Ok(json!({}));
    }
    if registry.len() >= 96 {
        // Reap only idle native listeners, never a page or an in-flight request.
        let idle = registry.iter().filter(|(_, route)| {
            route.drafts.is_none() && Arc::strong_count(route) == 2
                && route.created.elapsed() > Duration::from_secs(30)
        }).min_by_key(|(_, route)| route.created).map(|(base, _)| base.clone());
        if let Some(old) = idle.and_then(|base| registry.remove(&base)) {
            old.stop.cancel();
        }
    }
    ensure!(registry.len() < 96, "请关闭未使用的连接后重试");
    let socket = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await?;
    let route = make_route(
        socket.local_addr()?.to_string(),
        uuid::Uuid::new_v4().simple().to_string(),
        CancellationToken::new(),
    )?;
    let base = route.base();
    registry.insert(base.clone(), route.clone());
    tokio::spawn(listen(socket, route));
    Ok(json!({"base":base}))
}

async fn listen(socket: tokio::net::TcpListener, route: Arc<Route>) {
    let slots = Arc::new(tokio::sync::Semaphore::new(32));
    loop {
        let accepted = tokio::select! {
            _ = route.stop.cancelled() => break,
            result = socket.accept() => result,
        };
        let Ok((stream, _)) = accepted else { break };
        let Ok(slot) = slots.clone().try_acquire_owned() else { continue };
        let route = route.clone();
        let stop = route.stop.clone();
        tokio::spawn(async move {
            let _slot = slot;
            let connection = http1::Builder::new().serve_connection(
                TokioIo::new(stream), service_fn(move |request| serve(route.clone(), request)),
            );
            tokio::select! { _ = stop.cancelled() => {}, _ = connection => {} }
        });
    }
}

async fn local_state(route: &Route, drafts: &ViewStorage, req: Request<Incoming>) -> Response<Body> {
    let change = if req.method() == Method::GET {
        None
    } else {
        match Limited::new(req.into_body(), crate::local_state::MAX_VALUE + 16384).collect().await {
            Ok(data) => Some(data.to_bytes()),
            Err(_) => return failure(413, "Draft too large"),
        }
    };
    let authorized = route.authorized.lock().await;
    let Some(verified) = authorized.as_ref() else {
        return if change.is_none() {
            bytes(200, "application/json", Bytes::from_static(b"{}"))
        } else {
            failure(403, "Login required")
        };
    };
    match drafts.access(&verified.draft_identity, change).await {
        Ok(data) => bytes(200, "application/json", Bytes::from(data.to_string())),
        Err(_) => failure(503, "Draft storage unavailable"),
    }
}

async fn serve(route: Arc<Route>, req: Request<Incoming>) -> Result<Response<Body>, Infallible> {
    let host = format!("http://{}", route.address);
    let headers = req.headers();
    if headers.get_all("host").iter().count() != 1
        || headers.get("host").and_then(|v| v.to_str().ok()) != Some(&route.address)
        || headers.get_all("origin").iter().any(|v| v != &host && v != &route.origin)
        || req.uri().authority().is_some() || headers.contains_key("upgrade")
    {
        return Ok(failure(403, "Invalid local request"));
    }
    let prefix = format!("/d/{}", route.capability);
    let target = req.uri().path_and_query().map(|v| v.as_str()).unwrap_or("");
    let view = route.drafts.is_some();
    let path = req.uri().path();
    let scoped = target.strip_prefix(&prefix);
    let relative = path.strip_prefix(&prefix).unwrap_or(path);
    if view && req.method() == Method::GET && !relative.starts_with("/api/") && path != "/cmb-cloud-state" {
        // A local 200 would disarm the native saved-history fallback before
        // the first upstream request. Reuse the epoch needed for /api/auth.
        if scoped == Some("/") && route.upstream.get().is_none() && !route.session.lock().await.is_empty() {
            if let Err(error) = route.connect().await {
                use std::io::ErrorKind;
                if error.chain().any(|cause| {
                    cause.downcast_ref::<reqwest::Error>().is_some_and(reqwest::Error::is_timeout)
                        || cause.downcast_ref::<std::io::Error>().is_some_and(|e| matches!(e.kind(),
                            ErrorKind::ConnectionRefused | ErrorKind::NetworkUnreachable
                            | ErrorKind::HostUnreachable | ErrorKind::TimedOut))
                }) {
                    return Ok(failure(503, "Gateway unavailable"));
                }
            }
        }
        return Ok(if scoped.is_some() && relative == "/mobile-channel" {
            bytes(200, "text/html", Bytes::from_static(b"<!doctype html><title>Bridge</title>"))
        } else if scoped.is_some() && relative.starts_with('/') {
            web::direct_asset(relative, &host)
        } else if !path.starts_with("/d/") && !matches!(path, "/" | "/index.html") {
            web::direct_asset(path, &host)
        } else {
            failure(404, "Not found")
        });
    }
    if view && headers.get("X-CMB-Cloud-View").and_then(|v| v.to_str().ok()) != Some(&route.capability) {
        return Ok(failure(403, "View required"));
    }
    if req.method() != Method::GET && req.method() != Method::POST {
        return Ok(failure(405, "Unsupported method"));
    }
    if let Some(drafts) = route.drafts.as_ref().filter(|_| path == "/cmb-cloud-state") {
        return Ok(local_state(&route, drafts, req).await);
    }
    let target = scoped.unwrap_or(if view { target } else { "" }).to_owned();
    if !target.starts_with("/api/") || target.contains('\\') || target.contains('#')
        || target.len() > 32768 || (!view && matches!(relative, "/api/pair" | "/api/login"))
    {
        return Ok(failure(403, "Invalid route"));
    }
    let candidate = if let Some(nonce) = headers.get("X-CMB-Channel") {
        if !view {
            return Ok(failure(403, "View required"));
        }
        let peers = route.peers.lock().await;
        let Some(peer) = peers.get(nonce.to_str().unwrap_or("")) else {
            return Ok(failure(403, "Expired channel"));
        };
        peer.clone()
    } else {
        route.clone()
    };
    Ok(match forward(&candidate, req, &target).await {
        Ok(response) => response,
        Err(_) => failure(502, "无法验证电脑连接，请检查网络或使用电脑上的配对码"),
    })
}

fn native_cookie(supplied: &str, name: &str) -> Zeroizing<String> {
    let find = |expected: &str| supplied.split(';').map(str::trim).find(|value| {
        valid_cookie(value) && value.split_once('=').is_some_and(|pair| pair.0 == expected)
    });
    Zeroizing::new(find(name).or_else(|| find(LEGACY_COOKIE)).unwrap_or("").to_owned())
}

async fn forward(route: &Route, req: Request<Incoming>, path: &str) -> Result<Response<Body>> {
    let transport = route.connect().await?;
    let view = route.drafts.is_some() || route.staged;
    let (parts, body) = req.into_parts();
    let supplied = parts.headers.get("cookie").map(|v| v.to_str()).transpose()?.unwrap_or("");
    let method = parts.method;
    let url = url::Url::parse(&format!("{}{path}", route.origin))?;
    ensure!(
        url.origin().ascii_serialization() == route.origin && &url[url::Position::BeforePath..] == path,
        "Noncanonical path"
    );
    let mut body = Some(body);
    let mut retried = false;
    loop {
        let epoch = transport.epoch.lock().await.clone();
        let cookie = if view {
            route.session.lock().await.clone()
        } else {
            native_cookie(supplied, &epoch.name)
        };
        if let Some((name, _)) = cookie.split_once('=') {
            ensure!(name == epoch.name || name == LEGACY_COOKIE, "Gateway changed");
        }
        let proof = epoch.proof(&route.key, &route.origin, &method, path)?;
        let mut request = transport.client.request(method.clone(), url.clone())
            .header("Origin", &route.origin)
            .header("X-CMB-Device", proof)
            .header("Accept-Encoding", "identity");
        if !cookie.is_empty() {
            request = request.header("Cookie", cookie.as_str());
        }
        for name in [
            "content-type", "accept", "user-agent", "x-csrf-token", "range", "if-range",
            "if-none-match", "x-bridge-inbox-receipt", "x-bridge-inbox-followup", "x-chunk-sha256",
        ] {
            if let Some(value) = parts.headers.get(name) {
                request = request.header(name, value);
            }
        }
        if method == Method::POST {
            // Never spool a large upload or replay a write, even across changes of network.
            let length = parts.headers.get("content-length").context("Missing length")?
                .to_str()?.parse::<u64>()?;
            let stream = body.take().context("Request already sent")?.into_data_stream();
            request = request.header("Content-Length", length).body(reqwest::Body::wrap_stream(stream));
        }
        let response = request.send().await?;
        ensure!(!response.status().is_redirection() || response.status() == 304, "Unexpected redirect");
        if !retried && epoch.stale(&response)? {
            let mut live = transport.epoch.lock().await;
            if live.received == epoch.received {
                let updated = Epoch::load(&transport.client, &route.origin).await?;
                ensure!(updated.name == epoch.name, "Gateway changed");
                *live = updated;
            }
            if method == Method::GET && (response.status() == 401 || path == "/api/auth") {
                retried = true;
                continue;
            }
        }
        let mut reply = Response::builder().status(response.status());
        for (name, value) in response.headers() {
            match name.as_str() {
                "content-type" | "content-length" | "content-range" | "content-disposition" |
                "etag" | "accept-ranges" | "x-chunk-sha256" | "content-encoding" | "x-bridge-request-id" => {
                    reply = reply.header(name, value);
                }
                "set-cookie" if response.status().is_success() => {
                    if view {
                        route.update_cookie(&cookie, value.to_str()?, &epoch.name, path).await;
                    } else {
                        reply = reply.header(name, value);
                    }
                }
                _ => (),
            }
        }
        if view && method == Method::GET && path == "/api/auth" && response.status() == 200 {
            let auth = metadata(response).await?;
            route.record_auth(&auth, &cookie, &epoch.name).await?;
            return Ok(bytes(200, "application/json", Bytes::from(serde_json::to_vec(&auth)?)));
        }
        let stream = response.bytes_stream().map_ok(Frame::data).map(|v| v.map_err(std::io::Error::other));
        return Ok(reply.header("Cache-Control", "no-store")
            .header("X-Content-Type-Options", "nosniff")
            .header("Content-Security-Policy", "default-src 'none'; sandbox")
            .body(StreamBody::new(stream).boxed_unsync())?);
    }
}
