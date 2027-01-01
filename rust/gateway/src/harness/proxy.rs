use super::Process;
use crate::{
    api::error,
    auth::{Auth, RequestClient},
    server::Gateway,
};
use anyhow::{Context, Result, ensure};
use axum::{
    body::Body,
    extract::{Extension, Request, State},
    http::{HeaderMap, HeaderValue, Method, StatusCode, header},
    response::Response,
};
use futures_util::StreamExt;
use http_body_util::BodyExt;
use hyper::{body::Incoming, client::conn::http1, upgrade};
use hyper_util::rt::TokioIo;
use std::{
    net::Ipv4Addr,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::{
    net::TcpStream,
    sync::{Mutex, Semaphore},
    time::timeout,
};
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

mod headers;

const UNAVAILABLE: &str = "请在 Linux 控制台按 W 启动 Harness";
const INVALID: &str = "Harness 请求无效";
const DISCONNECTED: &str = "Harness 连接中断，请在 Linux 控制台检查运行状态";

struct Login {
    cookie: HeaderValue,
    expires: Instant,
}

pub(super) struct Endpoint {
    process: Process,
    port: u16,
    token: Zeroizing<String>,
    login: Mutex<Option<Login>>,
    cancel: CancellationToken,
    slots: Arc<Semaphore>,
}

impl Endpoint {
    pub(super) async fn open(
        process: &Process,
        port: u16,
        token: Zeroizing<String>,
        cancel: CancellationToken,
    ) -> Result<Self> {
        let endpoint = Self {
            process: process.clone(),
            port,
            token,
            login: Mutex::new(None),
            cancel,
            slots: Arc::new(Semaphore::new(48)),
        };
        endpoint.cookie().await?;
        Ok(endpoint)
    }

    async fn connect(&self) -> Result<http1::SendRequest<Body>> {
        let port = self.port;
        let socket = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).await?;
        let client = socket.local_addr()?.port();
        // accept() can lag connect(). Keep this exact socket open without
        // writing any bytes until its reverse tuple belongs to the child.
        let process = self.process.clone();
        tokio::task::spawn_blocking(move || -> Result<()> {
            let deadline = Instant::now() + Duration::from_secs(4);
            while Instant::now() < deadline {
                if process
                    .lock()
                    .unwrap()
                    .as_ref()
                    .context(UNAVAILABLE)?
                    .owns_connection(port, client)?
                {
                    return Ok(());
                }
                std::thread::sleep(Duration::from_millis(30));
            }
            anyhow::bail!(UNAVAILABLE)
        })
        .await??;
        let (sender, connection) = http1::handshake(TokioIo::new(socket)).await?;
        let cancel = self.cancel.clone();
        tokio::spawn(async move {
            let _ = cancel.run_until_cancelled(connection.with_upgrades()).await;
        });
        Ok(sender)
    }

    async fn cookie(&self) -> Result<HeaderValue> {
        let mut guard = self.login.lock().await;
        if let Some(login) = &*guard
            && login.expires > Instant::now()
        {
            return Ok(login.cookie.clone());
        }
        // Only the local handshake can refresh this cookie. Never retry a
        // browser request after an uncertain response from DSH.
        let login = timeout(Duration::from_secs(8), async {
            let mut sender = self.connect().await?;
            let request = hyper::Request::get(format!("/?token={}", self.token.as_str()))
                .header(header::HOST, format!("127.0.0.1:{}", self.port))
                .header(header::CONNECTION, "close")
                .body(Body::empty())?;
            let response = sender.send_request(request).await?;
            ensure!(response.status() == StatusCode::SEE_OTHER);
            headers::login(response.headers())
        })
        .await??;
        let cookie = login.cookie.clone();
        *guard = Some(login);
        Ok(cookie)
    }
}

#[derive(Clone)]
struct Access {
    auth: Arc<Auth>,
    client: RequestClient,
    cookies: HeaderMap,
    endpoint: Arc<Endpoint>,
}

impl Access {
    async fn revoked(self) {
        tokio::select! {
            _ = self.endpoint.cancel.cancelled() => {},
            _ = self.auth.access_revoked(&self.cookies,self.client) => {},
        }
    }

    fn allowed(&self) -> bool {
        !self.endpoint.cancel.is_cancelled()
            && self.auth.permitted(self.client.address)
            && self.auth.session(&self.cookies).is_some()
    }
}

pub(super) async fn serve(
    State(service): State<Arc<Gateway>>,
    Extension(client): Extension<RequestClient>,
    mut request: Request,
) -> Response {
    let Ok(target) = headers::target(&request) else {
        return error(StatusCode::BAD_REQUEST, INVALID);
    };
    let Some(endpoint) = service.harness.endpoint() else {
        return error(StatusCode::SERVICE_UNAVAILABLE, UNAVAILABLE);
    };
    let Ok(permit) = endpoint.slots.clone().try_acquire_owned() else {
        return error(StatusCode::TOO_MANY_REQUESTS, "Harness 连接数已达上限");
    };
    let mut cookies = HeaderMap::new();
    for cookie in request.headers().get_all(header::COOKIE) {
        cookies.append(header::COOKIE, cookie.clone());
    }
    let access = Access {
        auth: service.auth.clone(),
        client,
        cookies,
        endpoint,
    };
    let websocket = request.headers().contains_key(header::UPGRADE);
    let downstream = websocket.then(|| upgrade::on(&mut request));
    let (parts, body) = request.into_parts();
    let Ok(upstream) = headers::upstream(&parts, target, access.endpoint.port) else {
        return error(StatusCode::BAD_REQUEST, INVALID);
    };
    let forward = async {
        let mut upstream = upstream;
        let cookie = access.endpoint.cookie().await?;
        let mut sender = timeout(Duration::from_secs(5), access.endpoint.connect()).await??;
        ensure!(access.allowed());
        upstream.headers_mut().insert(header::COOKIE, cookie);
        let body = Body::from_stream(body.into_data_stream().take_until(access.clone().revoked()));
        let response = sender.send_request(upstream.map(|_| body)).await?;
        ensure!(access.allowed());
        if let Some(downstream) = downstream {
            return tunnel(access.clone(), downstream, &parts.headers, response, permit);
        }
        http(access.clone(), &service.origin, parts, response, permit).await
    };
    tokio::select! {
        biased;
        _ = access.clone().revoked() => error(StatusCode::FORBIDDEN,"访问已失效"),
        result = timeout(Duration::from_secs(120),forward) => match result {
            Ok(Ok(response)) => response,
            _ => error(StatusCode::BAD_GATEWAY,DISCONNECTED),
        }
    }
}

async fn http(
    access: Access,
    origin: &str,
    request: hyper::http::request::Parts,
    response: hyper::Response<Incoming>,
    permit: tokio::sync::OwnedSemaphorePermit,
) -> Result<Response> {
    let (parts, body) = response.into_parts();
    ensure!(!parts.status.is_informational());
    let head = request.method == Method::HEAD;
    let mut result = Response::new(Body::empty());
    *result.status_mut() = parts.status;
    *result.headers_mut() = headers::outgoing(&parts.headers, access.endpoint.port, head)?;
    if head
        || matches!(
            parts.status,
            StatusCode::NO_CONTENT | StatusCode::NOT_MODIFIED
        )
    {
        return Ok(result);
    }
    if matches!(request.uri.path(), "/harness/" | "/harness/index.html")
        && parts.status == StatusCode::OK
        && parts
            .headers
            .get(header::CONTENT_TYPE)
            .is_some_and(|t| t.as_bytes().starts_with(b"text/html"))
    {
        ensure!(
            parts
                .headers
                .get(header::CONTENT_ENCODING)
                .is_none_or(|e| e == "identity")
        );
        let page = axum::body::to_bytes(Body::new(body), 1024 * 1024).await?;
        let (html, policy) = headers::index(std::str::from_utf8(&page)?, origin)?;
        result
            .headers_mut()
            .append(header::CONTENT_SECURITY_POLICY, policy);
        *result.body_mut() = Body::from(html);
    } else {
        let stream = body
            .into_data_stream()
            .take_until(access.revoked())
            .inspect(move |_| {
                let _ = &permit;
            });
        *result.body_mut() = Body::from_stream(stream);
    }
    Ok(result)
}

fn tunnel(
    access: Access,
    downstream: upgrade::OnUpgrade,
    headers: &HeaderMap,
    mut upstream: hyper::Response<Incoming>,
    permit: tokio::sync::OwnedSemaphorePermit,
) -> Result<Response> {
    ensure!(upstream.status() == StatusCode::SWITCHING_PROTOCOLS);
    let accept =
        tungstenite::handshake::derive_accept_key(headers[header::SEC_WEBSOCKET_KEY].as_bytes());
    let values = upstream.headers();
    ensure!(
        values
            .get(header::SEC_WEBSOCKET_ACCEPT)
            .is_some_and(|value| value == accept.as_str())
            && values
                .get(header::UPGRADE)
                .is_some_and(|value| value.as_bytes().eq_ignore_ascii_case(b"websocket"))
            && headers::connection_upgrade(values)
            && !values.contains_key(header::SEC_WEBSOCKET_EXTENSIONS)
    );
    let mut reply = hyper::Response::builder()
        .status(StatusCode::SWITCHING_PROTOCOLS)
        .header(header::CONNECTION, "Upgrade")
        .header(header::UPGRADE, "websocket")
        .header(header::SEC_WEBSOCKET_ACCEPT, accept);
    if let Some(selected) = values.get(header::SEC_WEBSOCKET_PROTOCOL) {
        ensure!(
            headers
                .get(header::SEC_WEBSOCKET_PROTOCOL)
                .and_then(|h| h.to_str().ok())
                .is_some_and(|offered| offered.split(',').any(|p| selected == p.trim()))
        );
        reply = reply.header(header::SEC_WEBSOCKET_PROTOCOL, selected);
    }
    let reply = reply.body(Body::empty())?;
    let upstream = upgrade::on(&mut upstream);
    tokio::spawn(async move {
        let _permit = permit;
        let transfer = async {
            if let Ok((client, server)) = tokio::try_join!(downstream, upstream) {
                // Hyper upgrades preserve bytes already read after both handshakes.
                let _ = tokio::io::copy_bidirectional(
                    &mut TokioIo::new(client),
                    &mut TokioIo::new(server),
                )
                .await;
            }
        };
        tokio::select! { _ = access.revoked()=>{}, _=transfer=>{} }
    });
    Ok(reply)
}
