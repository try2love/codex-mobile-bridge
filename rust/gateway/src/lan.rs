//! LAN TLS and the phone's cookieless, origin-bound trust bootstrap.
use crate::{auth::Auth, server::Gateway};
use anyhow::{Context, Result, ensure};
use axum::{
    Json,
    extract::{Extension, Query, State, connect_info::Connected},
    http::{Method, StatusCode, header},
    response::{IntoResponse, Response},
    serve::{IncomingStream, Listener},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use bridge_storage::{
    Directory, replace,
    session_transfer::{RouteRenewRequest, hmac_sha256_hex},
};
use hyper::{Request, body::Incoming, server::conn::http1, service::service_fn};
use hyper_util::rt::TokioIo;
use rcgen::{
    BasicConstraints, CertificateParams, DistinguishedName, DnType, ExtendedKeyUsagePurpose, IsCa,
    Issuer, KeyPair, KeyUsagePurpose,
};
use serde::Deserialize;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{convert::Infallible, io, net::SocketAddr, sync::Arc, time::Duration};
use time::{Duration as Days, OffsetDateTime};
use tokio::{
    net::{TcpListener, TcpStream},
    task::JoinSet,
    time::timeout,
};
use tokio_rustls::{
    TlsAcceptor,
    rustls::{
        self, ServerConfig,
        pki_types::{CertificateDer, PrivatePkcs8KeyDer, pem::PemObject},
    },
    server::TlsStream,
};
use zeroize::Zeroizing;

pub(crate) struct PublicIdentity {
    pub certificate: String,
    pub endpoints: Vec<String>,
    digest: String,
}

pub(crate) struct Configuration {
    pub public: Option<PublicIdentity>,
    pub listeners: Vec<Option<TlsAcceptor>>,
}

pub(crate) fn origin(address: SocketAddr) -> String {
    if address.ip().is_loopback() {
        format!("http://{address}")
    } else if address.port() == 443 {
        format!("https://{}", address.ip())
    } else {
        format!("https://{address}")
    }
}

fn parameters(name: String, days: i64) -> CertificateParams {
    let mut subject = DistinguishedName::new();
    subject.push(DnType::CommonName, name);
    let now = OffsetDateTime::now_utc();
    let mut params = CertificateParams::default();
    params.distinguished_name = subject;
    params.not_before = now - Days::days(1);
    params.not_after = now + Days::days(days);
    params
}

fn identity(directory: &Directory) -> Result<(CertificateDer<'static>, Issuer<'static, KeyPair>)> {
    let pem = match directory.lan_identity()? {
        Some(bytes) => Zeroizing::new(bytes),
        None => {
            let key = KeyPair::generate()?;
            let mut params = parameters(
                format!("Mobile Bridge LAN {}", uuid::Uuid::new_v4().simple()),
                7300,
            );
            params.is_ca = IsCa::Ca(BasicConstraints::Constrained(0));
            params.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
            let root = params.self_signed(&key)?;
            let mut data = Zeroizing::new(key.serialize_pem().into_bytes());
            data.extend_from_slice(root.pem().as_bytes());
            replace(&directory.root().join("lan-identity.pem"), &data)?;
            data
        }
    };
    let certificate = CertificateDer::from_pem_slice(&pem)?;
    let key = PrivatePkcs8KeyDer::from_pem_slice(&pem)?;
    let pair = KeyPair::try_from(key.secret_pkcs8_der())?;
    let provider = rustls::crypto::aws_lc_rs::default_provider();
    rustls::sign::CertifiedKey::from_der(vec![certificate.clone()], key.into(), &provider)?
        .keys_match()?;
    let issuer = Issuer::from_ca_cert_der(&certificate, pair)?;
    ensure!(
        issuer.key_usages().contains(&KeyUsagePurpose::KeyCertSign),
        "网关证书无法签发局域网证书"
    );
    Ok((certificate, issuer))
}

pub(crate) fn configure(directory: &Directory, listeners: &[TcpListener]) -> Result<Configuration> {
    let mut result = Configuration {
        public: None,
        listeners: vec![None; listeners.len()],
    };
    if listeners.iter().all(|listener| {
        listener
            .local_addr()
            .is_ok_and(|address| address.ip().is_loopback())
    }) {
        return Ok(result);
    }
    let (root, issuer) = identity(directory).context("无法启用局域网 HTTPS，请检查网关证书")?;
    let mut endpoints = Vec::new();
    for (slot, listener) in result.listeners.iter_mut().zip(listeners) {
        let address = listener.local_addr()?;
        if address.ip().is_loopback() {
            continue;
        }
        let mut params = parameters(address.ip().to_string(), 365);
        params
            .subject_alt_names
            .push(rcgen::SanType::IpAddress(address.ip()));
        params
            .extended_key_usages
            .push(ExtendedKeyUsagePurpose::ServerAuth);
        params.use_authority_key_identifier_extension = true;
        let key = KeyPair::generate()?;
        let certificate = params.signed_by(&key, &issuer)?;
        let config = ServerConfig::builder_with_provider(Arc::new(
            rustls::crypto::aws_lc_rs::default_provider(),
        ))
        .with_safe_default_protocol_versions()?
        .with_no_client_auth()
        .with_single_cert(
            vec![certificate.der().clone()],
            PrivatePkcs8KeyDer::from(key.serialize_der()).into(),
        )?;
        *slot = Some(TlsAcceptor::from(Arc::new(config)));
        endpoints.push(origin(address));
    }
    result.public = Some(PublicIdentity {
        certificate: STANDARD.encode(root.as_ref()),
        digest: hex::encode(Sha256::digest(root.as_ref())),
        endpoints,
    });
    Ok(result)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Challenge {
    id: String,
    challenge: String,
}

fn valid_challenge(id: &str, challenge: &str) -> bool {
    [id, challenge].iter().all(|s| {
        s.len() == 64
            && s.bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RouteChallenge {
    id: String,
    challenge: String,
    device: String,
}

pub(crate) async fn prove(
    State(gateway): State<Arc<Gateway>>,
    Extension(client): Extension<crate::auth::RequestClient>,
    Query(input): Query<RouteChallenge>,
) -> Response {
    if !valid_challenge(&input.id, &input.challenge) {
        return StatusCode::BAD_REQUEST.into_response();
    }
    if !gateway.secure_transport()
        || input.device != gateway.display_id
        || !gateway.auth.permitted(client.address)
    {
        return StatusCode::FORBIDDEN.into_response();
    }
    let Some(verifier) = gateway.auth.route_verifier(&gateway.origin, &input.id) else {
        return StatusCode::FORBIDDEN.into_response();
    };
    let message = format!("{}\n{}\n{}", input.device, gateway.origin, input.challenge);
    Json(json!({"deviceId":input.device,"proof":hmac_sha256_hex(&verifier, &message)}))
        .into_response()
}

pub(crate) async fn renew(
    State(gateway): State<Arc<Gateway>>,
    headers: axum::http::HeaderMap,
    Json(input): Json<RouteRenewRequest>,
) -> Response {
    if !gateway.secure_transport() {
        return StatusCode::FORBIDDEN.into_response();
    }
    match gateway
        .auth
        .renew_routes(&headers, &gateway.display_id, &input)
    {
        Ok(true) => Json(json!({"bound":true})).into_response(),
        Ok(false) => StatusCode::FORBIDDEN.into_response(),
        Err(_) => StatusCode::SERVICE_UNAVAILABLE.into_response(),
    }
}

fn bootstrap(request: Request<Incoming>, auth: &Auth, origin: &str, peer: SocketAddr) -> Response {
    let headers = request.headers();
    let uri = request.uri();
    if request.method() != Method::GET
        || uri.path() != "/api/connection/certificate"
        || uri.authority().is_some()
        || uri.scheme().is_some()
        || headers.get_all(header::HOST).iter().count() != 1
        || headers.get(header::HOST).and_then(|v| v.to_str().ok())
            != origin.strip_prefix("https://")
        || [
            header::COOKIE,
            header::AUTHORIZATION,
            header::ORIGIN,
            header::TRANSFER_ENCODING,
            header::UPGRADE,
        ]
        .iter()
        .any(|name| headers.contains_key(name))
        || headers.contains_key("x-cmb-device")
        || headers
            .get(header::CONTENT_LENGTH)
            .is_some_and(|v| v != "0")
        || !auth.permitted(peer.ip())
    {
        return StatusCode::FORBIDDEN.into_response();
    }
    let Ok(Query(query)) = Query::<Challenge>::try_from_uri(uri) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    if !valid_challenge(&query.id, &query.challenge) {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let Some(public) = &auth.lan else {
        return StatusCode::FORBIDDEN.into_response();
    };
    let Some(verifier) = auth.bootstrap_verifier(origin, &query.id) else {
        return StatusCode::FORBIDDEN.into_response();
    };
    let message = format!(
        "cmb-lan-v1\n{origin}\n{}\n{}",
        query.challenge, public.digest
    );
    (
        [
            (header::CACHE_CONTROL, "no-store"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        ],
        Json(
            json!({"certificate":public.certificate, "proof":hmac_sha256_hex(&verifier, &message)}),
        ),
    )
        .into_response()
}

struct SecureListener {
    socket: TcpListener,
    acceptor: TlsAcceptor,
    gateway: Arc<Gateway>,
    handshakes: JoinSet<Option<(TlsStream<TcpStream>, SocketAddr)>>,
}

#[derive(Clone, Copy)]
pub(crate) struct LanPeer {
    pub address: SocketAddr,
}
impl Connected<IncomingStream<'_, SecureListener>> for LanPeer {
    fn connect_info(stream: IncomingStream<'_, SecureListener>) -> Self {
        Self {
            address: *stream.remote_addr(),
        }
    }
}

async fn negotiate(
    stream: TcpStream,
    peer: SocketAddr,
    acceptor: TlsAcceptor,
    gateway: Arc<Gateway>,
) -> Option<(TlsStream<TcpStream>, SocketAddr)> {
    let mut first = [0];
    stream.peek(&mut first).await.ok()?;
    match first[0] {
        0x16 => Some((acceptor.accept(stream).await.ok()?, peer)),
        b'G' => {
            // The cleartext connection has its own one-request service. It can
            // never reach the gateway router, even through keep-alive or upgrade.
            let public = service_fn(move |request| {
                std::future::ready(Ok::<_, Infallible>(bootstrap(
                    request,
                    &gateway.auth,
                    &gateway.origin,
                    peer,
                )))
            });
            let _ = http1::Builder::new()
                .keep_alive(false)
                .max_buf_size(8192)
                .serve_connection(TokioIo::new(stream), public)
                .await;
            None
        }
        _ => None,
    }
}

impl Listener for SecureListener {
    type Io = TlsStream<TcpStream>;
    type Addr = SocketAddr;
    fn local_addr(&self) -> io::Result<SocketAddr> {
        self.socket.local_addr()
    }
    async fn accept(&mut self) -> (Self::Io, SocketAddr) {
        loop {
            tokio::select! {
                done = self.handshakes.join_next(), if !self.handshakes.is_empty() => {
                    if let Some(Ok(Some(connection))) = done { return connection; }
                }
                (stream, peer) = Listener::accept(&mut self.socket), if self.handshakes.len() < 64 => {
                    let work = negotiate(stream, peer, self.acceptor.clone(), self.gateway.clone());
                    self.handshakes.spawn(async move { timeout(Duration::from_secs(8), work).await.ok().flatten() });
                }
            }
        }
    }
}

pub(crate) async fn serve(
    socket: TcpListener,
    acceptor: TlsAcceptor,
    gateway: Arc<Gateway>,
) -> io::Result<()> {
    let shutdown = gateway.shutdown.clone();
    let router = crate::api::router(gateway.clone());
    let listener = SecureListener {
        socket,
        acceptor,
        gateway,
        handshakes: JoinSet::new(),
    };
    axum::serve(
        listener,
        router.into_make_service_with_connect_info::<LanPeer>(),
    )
    .with_graceful_shutdown(shutdown.cancelled_owned())
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn gateway_anchor_is_private_stable_and_never_replaced_on_read_error() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let a = Directory::open(temp.path().join("a"))?;
        let b = Directory::open(temp.path().join("b"))?;
        let (first, _) = identity(&a)?;
        assert_eq!(first, identity(&a)?.0);
        assert_ne!(first, identity(&b)?.0);
        let path = a.root().join("lan-identity.pem");
        replace(&path, b"damaged")?;
        assert!(identity(&a).is_err());
        assert_eq!(std::fs::read(path)?, b"damaged");
        Ok(())
    }
}
