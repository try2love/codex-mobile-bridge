use anyhow::{Context, Result, bail, ensure};
use axum::{
    Router,
    extract::{State, WebSocketUpgrade},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    net::Ipv4Addr,
    path::PathBuf,
    process::Stdio,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use subtle::ConstantTimeEq;
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream},
    process::Command,
    task::JoinSet,
    time::timeout,
};
use tokio_rustls::{TlsConnector, rustls::ClientConfig};
use tokio_tungstenite::tungstenite::{Message, client::IntoClientRequest};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::api::Shared;
use bridge_storage::cloud::exact_origin;
use tokio::time::Instant;

mod account;
mod forward;
#[cfg(target_os = "linux")]
mod linux;
mod mobile;
mod runtime;
pub use account::CloudProfile;
#[cfg(target_os = "linux")]
pub use linux::{CloudEnrollment, CloudRegistration};
pub use runtime::CloudConnection;

// Only the in-process dispatcher can attach this marker. No HTTP header grants it.
#[derive(Clone)]
pub(crate) struct WebRequest(());
#[derive(Clone)]
pub(crate) struct MobileRequest(());

const PROTOCOL: &str = "bridge-web-proxy-v1";

#[derive(Deserialize)]
pub(crate) struct Device {
    pub(crate) id: Uuid,
    pub(crate) account_id: Uuid,
    pub(crate) device_token: String,
}

pub(crate) struct Authority {
    device: Device,
    origin: String,
    web_origin: String,
    client: reqwest::Client,
    tls: Arc<ClientConfig>,
    helper: PathBuf,
    _helper_file: Option<std::fs::File>,
    service: Shared,
    router: Router,
    online: Arc<AtomicBool>,
    generation: CancellationToken,
    streams: Arc<tokio::sync::Semaphore>,
    mobile: Option<Arc<mobile::Authority>>,
    web_allowed: bool,
}

async fn response_json(request: reqwest::RequestBuilder) -> Result<Value> {
    let mut response = request.send().await?;
    ensure!(
        response.status() == StatusCode::OK,
        "cloud request rejected"
    );
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        ensure!(
            bytes.len() + chunk.len() <= 64 * 1024,
            "oversized cloud response"
        );
        bytes.extend_from_slice(&chunk);
    }
    Ok(serde_json::from_slice(&bytes)?)
}

impl Authority {
    fn check_grant(&self, scope: Uuid, value: &Value) -> Result<()> {
        let settings = &value["settings"];
        ensure!(
            !scope.is_nil()
                && value["protocol"] == "vnt-v1"
                && value["origin"] == self.origin
                && value["web_origin"] == self.web_origin
                && value["account_id"] == self.device.account_id.to_string()
                && value["device_id"] == self.device.id.to_string()
                && settings["scope_id"] == scope.to_string()
                && settings["role"] == "gateway"
                && settings["credential"] == self.device.device_token
                && settings["service"] == "bridge.web.v1"
                && settings["server"]
                    == format!(
                        "{}/v1/transport/connect",
                        self.origin.replacen("https:", "wss:", 1)
                    )
                && settings["generation"].as_u64().is_some_and(|n| n > 0),
            "foreign transport grant"
        );
        Ok(())
    }

    async fn grant(&self, scope: Uuid, mobile: bool) -> Result<Value> {
        let request = self
            .client
            .post(format!("{}/v1/transport/gateway/{scope}", self.origin))
            .bearer_auth(&self.device.device_token)
            .json(&json!({}));
        let value = response_json(request).await?;
        if mobile {
            let authority = self.mobile.as_ref().context("手机接入未启用")?;
            authority.check_grant(self, scope, &value)?;
        } else {
            ensure!(self.web_allowed, "云网页访问已关闭");
            self.check_grant(scope, &value)?;
        }
        Ok(value)
    }
}

struct Scope {
    authority: Arc<Authority>,
    id: Uuid,
    generation: u64,
    settings: Value,
    session: Uuid,
    local: String,
    claimed: AtomicBool,
    mobile: bool,
    done: CancellationToken,
}

async fn accept(
    State(scope): State<Arc<Scope>>,
    headers: HeaderMap,
    upgrade: WebSocketUpgrade,
) -> Response {
    let protocol = if scope.mobile {
        "bridge-noise-v1"
    } else {
        PROTOCOL
    };
    if scope.done.is_cancelled()
        || headers.contains_key("origin")
        || [
            "sec-websocket-protocol",
            "x-bridge-local",
            "x-bridge-scope",
            "x-bridge-generation",
        ]
        .iter()
        .any(|key| headers.get_all(*key).iter().count() != 1)
        || headers
            .get("sec-websocket-protocol")
            .is_none_or(|v| v != protocol)
        || headers
            .get("x-bridge-local")
            .is_none_or(|v| !bool::from(v.as_bytes().ct_eq(scope.local.as_bytes())))
        || headers
            .get("x-bridge-scope")
            .is_none_or(|v| v != scope.id.to_string().as_str())
        || headers
            .get("x-bridge-generation")
            .is_none_or(|v| v != scope.generation.to_string().as_str())
        || scope.claimed.swap(true, Ordering::AcqRel)
    {
        return StatusCode::FORBIDDEN.into_response();
    }
    let failed = scope.done.clone().drop_guard();
    let Ok(grant) = scope.authority.grant(scope.id, scope.mobile).await else {
        return StatusCode::FORBIDDEN.into_response();
    };
    if grant["settings"] != scope.settings
        || (!scope.mobile && grant["web_session_id"] != scope.session.to_string())
    {
        return StatusCode::FORBIDDEN.into_response();
    }
    upgrade
        .protocols([protocol])
        .max_message_size(32818)
        .on_upgrade(move |socket| async move {
            let _complete = failed;
            tokio::select! {
                biased;
                _ = scope.done.cancelled() => (),
                _ = scope.authority.service.shutdown.cancelled() => (),
                _ = async { if scope.mobile { let _ = mobile::serve(socket, &scope).await; } else { let _ = forward::serve(socket, &scope).await; } } => (),
            }
        })
}

async fn serve_scope(authority: Arc<Authority>, id: Uuid) -> Result<()> {
    serve_scope_kind(authority, id, false).await
}
async fn serve_scope_kind(authority: Arc<Authority>, id: Uuid, mobile: bool) -> Result<()> {
    let grant = authority.grant(id, mobile).await?;
    let done = authority.generation.child_token();
    let _cancel = done.clone().drop_guard();
    let local = URL_SAFE_NO_PAD.encode(rand::random::<[u8; 32]>());
    let session: Uuid = if mobile {
        Uuid::new_v4()
    } else {
        serde_json::from_value(grant["web_session_id"].clone())?
    };
    ensure!(!session.is_nil());
    let scope = Arc::new(Scope {
        authority,
        id,
        local: local.clone(),
        done: done.clone(),
        generation: grant["settings"]["generation"]
            .as_u64()
            .context("missing generation")?,
        session,
        settings: grant["settings"].clone(),
        claimed: AtomicBool::new(false),
        mobile,
    });
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
    let request = json!({"settings":grant["settings"],"local_credential":local,"service_port":listener.local_addr()?.port()});
    let service = Router::new()
        .route(
            if mobile {
                "/bridge-vnt"
            } else {
                "/bridge-web-vnt"
            },
            get(accept),
        )
        .with_state(scope.clone());
    let mut helper = Command::new(&scope.authority.helper)
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    let mut stdin = helper.stdin.take().unwrap();
    stdin.write_all(format!("{request}\n").as_bytes()).await?;
    let mut lines = BufReader::new(helper.stdout.take().unwrap()).lines();
    let server = std::future::IntoFuture::into_future(axum::serve(listener, service));
    tokio::pin!(server);
    let first = timeout(Duration::from_secs(30), lines.next_line())
        .await??
        .context("VNT exited")?;
    ensure!(
        serde_json::from_str::<Value>(&first)
            .is_ok_and(|v| v["ready"] == true && v["protocol"] == "vnt-v1"),
        "VNT not ready"
    );
    let deadline = tokio::time::sleep(Duration::from_secs(60));
    tokio::pin!(deadline);
    loop {
        tokio::select! {
            _ = done.cancelled() => break,
            _ = &mut deadline, if !scope.claimed.load(Ordering::Acquire) => break,
            result = &mut server => { result?; bail!("VNT listener stopped"); },
            line = lines.next_line() => if line?.is_none() {break;},
        }
    }
    drop(stdin);
    if timeout(Duration::from_secs(3), helper.wait())
        .await
        .is_err()
    {
        helper.kill().await?;
    }
    Ok(())
}

#[cfg(test)]
#[tokio::test]
async fn web_sessions_are_ephemeral_and_only_the_web_router_accepts_them() -> Result<()> {
    use crate::auth::{Auth, LoginProof};
    use axum::{body::Body, http::Request};
    use bridge_storage::{AuthStateStore, Directory, Profile};
    use std::time::{SystemTime, UNIX_EPOCH};
    let temp = tempfile::tempdir()?;
    let directory = Directory::open(temp.path().join("profile"))?;
    let profile = Profile::new(temp.path().to_owned(), 0, "isolated-cloud-password")?;
    directory.initialize(&profile)?;
    let open = || Auth::open(&profile, AuthStateStore::open(&directory)?);
    let auth = open()?;
    let expires = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs() + 120;
    let peer = Ipv4Addr::LOCALHOST.into();
    let mut logins = vec![];
    for proof in [
        LoginProof::CloudWeb { expires },
        LoginProof::VerifiedPassword,
        LoginProof::CloudMobile { expires },
    ] {
        let (cookie, _) = auth
            .create_bound(&HeaderMap::new(), 12, peer, proof, None)
            .unwrap();
        let mut headers = HeaderMap::new();
        headers.insert("cookie", cookie.split(';').next().unwrap().parse()?);
        logins.push(headers);
    }
    let reopened = open()?;
    for (i, headers) in logins.iter().enumerate() {
        assert_eq!(reopened.session(headers).is_some(), i == 1);
        for source in 0..3 {
            let mut request = Request::new(Body::empty());
            *request.headers_mut() = headers.clone();
            if source == 0 {
                request.extensions_mut().insert(WebRequest(()));
            } else if source == 2 {
                request.extensions_mut().insert(MobileRequest(()));
            }
            auth.inspect_device(
                &mut request,
                Uuid::new_v4(),
                "http://127.0.0.1:8787",
                peer,
                true,
            );
            assert_eq!(auth.session(request.headers()).is_some(), source == i);
        }
    }
    auth.logout(&logins[0]).unwrap();
    assert!(auth.session(&logins[0]).is_none());
    assert!(auth.session(&logins[1]).is_some());
    Ok(())
}

#[cfg(test)]
#[test]
fn origin_requires_a_single_canonical_https_authority() {
    for bad in [
        "http://example.org",
        "https://example.org:443",
        "https://example.org:0",
        "https://example.org/",
        "https://user@example.org",
        "https://EXAMPLE.org",
        "https://127.1",
        "https://example.org?q=1",
    ] {
        assert!(exact_origin(bad).is_err(), "{bad}");
    }
    assert!(exact_origin("https://[::1]:8443").is_ok());
}

#[cfg(test)]
#[tokio::test]
#[ignore = "requires the pinned account-Web fixture"]
async fn account_enrollment() -> Result<()> {
    let ca = std::fs::read(std::env::var_os("BRIDGE_VNT_FIXTURE_CERT").context("missing cert")?)?;
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(10))
        .tls_certs_only([reqwest::Certificate::from_pem(&ca)?])
        .build()?;
    let origin = "https://127.0.0.1:18878";
    let (profile, access) =
        account::login(&client, origin, "web-fixture", "test-only-password-123").await?;
    ensure!(profile.web_origin == "https://127.0.0.1:18879");
    let mut credential = account::Credential::new(profile);
    credential.register(&client, &access).await?;
    let directory = |token: &str| {
        client
            .get(format!("{origin}/v1/gateway/bindings"))
            .bearer_auth(token)
    };
    response_json(directory(&credential.device_token)).await?;
    let original = credential.device_token.clone();
    credential.register(&client, &access).await?;
    ensure!(credential.device_token != original);
    ensure!(matches!(
        directory(&original).send().await?.status().as_u16(),
        401 | 403
    ));
    response_json(directory(&credential.device_token)).await?;

    // A login from the disabled state moves the same gateway to a new
    // session. Revoking the previous login must leave the new device usable.
    let (replacement, next_access) =
        account::login(&client, origin, "web-fixture", "test-only-password-123").await?;
    ensure!(replacement.account_id == credential.profile.account_id);
    ensure!(next_access != access);
    let previous_device = credential.device_token.clone();
    credential.register(&client, &next_access).await?;
    account::logout(&client, origin, &access).await?;
    ensure!(matches!(
        directory(&previous_device).send().await?.status().as_u16(),
        401 | 403
    ));
    response_json(directory(&credential.device_token)).await?;
    account::logout(&client, origin, &next_access).await?;
    ensure!(matches!(
        directory(&credential.device_token)
            .send()
            .await?
            .status()
            .as_u16(),
        401 | 403
    ));
    Ok(())
}

#[cfg(test)]
pub(crate) async fn fixture_connection(
    device: Device,
    ca: &[u8],
    helper: PathBuf,
    service: Shared,
    router: Router,
) -> Result<()> {
    use tokio_rustls::rustls::{
        RootCertStore,
        pki_types::{CertificateDer, pem::PemObject},
    };
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(10))
        .tls_certs_only([reqwest::Certificate::from_pem(ca)?])
        .build()?;
    let mut roots = RootCertStore::empty();
    roots.add(CertificateDer::from_pem_slice(ca)?)?;
    let tls = ClientConfig::builder()
        .with_root_certificates(roots)
        .with_no_client_auth();
    connect(Arc::new(Authority {
        device,
        client,
        tls: Arc::new(tls),
        helper,
        service,
        router,
        _helper_file: None,
        origin: "https://127.0.0.1:18878".into(),
        web_origin: "https://127.0.0.1:18879".into(),
        online: Default::default(),
        generation: CancellationToken::new(),
        streams: Arc::new(tokio::sync::Semaphore::new(64)),
        mobile: None,
        web_allowed: true,
    }))
    .await
}

async fn connect(authority: Arc<Authority>) -> Result<()> {
    ensure!(!authority.service.local_management && !authority.service.shutdown.is_cancelled());
    let _revoke_scopes = authority.generation.clone().drop_guard();
    let origin = exact_origin(&authority.origin)?;
    exact_origin(&authority.web_origin)?;
    let host = origin.host().context("missing host")?;
    let host = match host {
        url::Host::Domain(name) => name.to_owned(),
        url::Host::Ipv4(ip) => ip.to_string(),
        url::Host::Ipv6(ip) => ip.to_string(),
    };
    let endpoint = format!(
        "{}/v1/ws/gateway",
        authority.origin.replacen("https:", "wss:", 1)
    );
    let mut request = endpoint.into_client_request()?;
    request.headers_mut().insert(
        "authorization",
        format!("Bearer {}", authority.device.device_token).parse()?,
    );
    request.headers_mut().insert(
        "x-bridge-web",
        if authority.web_allowed {
            "enabled"
        } else {
            "disabled"
        }
        .parse()?,
    );
    request
        .headers_mut()
        .insert("x-bridge-control", "access-v1".parse()?);
    request
        .headers_mut()
        .insert("x-bridge-events", "directory-v1".parse()?);
    request
        .headers_mut()
        .insert("sec-websocket-protocol", "bridge-control-v1".parse()?);
    let handshake = async {
        let socket = TcpStream::connect((host.as_str(), origin.port().unwrap_or(443))).await?;
        let stream = TlsConnector::from(authority.tls.clone())
            .connect(host.try_into()?, socket)
            .await?;
        let config = tokio_tungstenite::tungstenite::protocol::WebSocketConfig::default()
            .max_message_size(Some(32819))
            .max_frame_size(Some(32819));
        Ok::<_, anyhow::Error>(
            tokio_tungstenite::client_async_with_config(request, stream, Some(config)).await?,
        )
    };
    let (mut control, response) = timeout(Duration::from_secs(12), handshake).await??;
    ensure!(
        response
            .headers()
            .get("sec-websocket-protocol")
            .is_some_and(|v| v == "bridge-control-v1")
    );
    authority.online.store(true, Ordering::Release);
    #[cfg(test)]
    eprintln!("Account Web control connected");
    let mut heartbeat = tokio::time::interval(Duration::from_secs(20));
    heartbeat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut last_seen = Instant::now();
    let mut active = std::collections::HashSet::<Uuid>::new();
    let mut tasks = JoinSet::new();
    loop {
        tokio::select! {
            _ = authority.service.shutdown.cancelled() => return Ok(()),
            _ = heartbeat.tick() => {
                ensure!(last_seen.elapsed() < Duration::from_secs(55), "control timeout");
                timeout(Duration::from_secs(5), control.send(Message::Ping(Default::default()))).await??;
            }
            result = tasks.join_next(), if !tasks.is_empty() => {
                let scope = result.unwrap()?;
                active.remove(&scope);
            },
            msg = control.next() => {
                last_seen = Instant::now();
                match msg.context("control ended")?? {
                Message::Text(text) => {
                    let event:Value = serde_json::from_str(&text)?;
                    if event["kind"]=="access_changed" && event["origin"]==authority.origin
                        && event["account_id"]==authority.device.account_id.to_string()
                        && event["device_id"]==authority.device.id.to_string() {bail!("云设备授权已变化，重新核验连接");}
                    if event["kind"] == "transport_ready" && ((event["service"] == "bridge.web.v1" && authority.web_allowed)
                        || (event["service"] == "bridge.mobile.v1" && authority.mobile.is_some())) {
                        ensure!(event["origin"] == authority.origin && event["account_id"] == authority.device.account_id.to_string()
                            && event["device_id"] == authority.device.id.to_string(), "foreign transport signal");
                        let scope:Uuid = serde_json::from_value(event["scope_id"].clone())?;
                        if !scope.is_nil() && active.len() < 64 && active.insert(scope) {
                            let auth = authority.clone();
                            let mobile = event["service"] == "bridge.mobile.v1";
                            tasks.spawn(async move { if mobile { let _ = serve_scope_kind(auth,scope,true).await; } else { let _ = serve_scope(auth,scope).await; } scope });
                        }
                    }
                },
                Message::Ping(_) => timeout(Duration::from_secs(5),control.flush()).await??,
                Message::Close(_) => bail!("control disconnected"),
                Message::Pong(_) => (),
                _ => bail!("unexpected control frame"),
                }
            }
        }
    }
}
