//! Private process adapter. Configuration arrives on stdin; stdout contains no credentials.
use anyhow::{Context, Result, ensure};
use bridge_vnt::{MOBILE_SERVICE, ProbeRole, Runtime, Settings};
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use std::{net::Ipv4Addr, sync::Arc, time::Duration};
use subtle::ConstantTimeEq;
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream},
    sync::Semaphore,
};
use tokio_tungstenite::{
    accept_hdr_async_with_config, client_async_with_config,
    tungstenite::{
        Message,
        client::IntoClientRequest,
        handshake::server::{Request, Response},
        protocol::WebSocketConfig,
    },
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    settings: Settings,
    /// Trusted Bridge ingress, chosen by the parent process, never by a peer.
    #[serde(default)]
    service_port: Option<u16>,
    local_credential: String,
    #[serde(default)]
    probe_responder: bool,
}
#[tokio::main]
async fn main() {
    if run().await.is_err() {
        eprintln!("bridge_vnt_failed");
        std::process::exit(1);
    }
}
async fn run() -> Result<()> {
    let mut input = BufReader::new(tokio::io::stdin()).take(16385);
    let mut line = String::new();
    input.read_line(&mut line).await?;
    ensure!(
        line.len() <= 16384 && line.ends_with('\n'),
        "invalid private input"
    );
    let config: Input = serde_json::from_str(&line)?;
    ensure!(config.service_port != Some(0), "invalid ingress");
    ensure!(
        config.local_credential.len() == 43
            && config
                .local_credential
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_')),
        "invalid local credential"
    );
    ensure!(
        config.service_port.is_some() == (config.settings.role == "gateway"),
        "invalid adapter role"
    );
    let (path, protocol) = if config.settings.service == MOBILE_SERVICE {
        ("/bridge-vnt", "bridge-noise-v1")
    } else {
        ("/bridge-web-vnt", "bridge-web-proxy-v1")
    };
    let scope = config.settings.scope_id.clone();
    let generation = config.settings.generation.to_string();
    let local_credential: Arc<str> = Arc::from(config.local_credential);
    let runtime = start(config.settings, config.probe_responder).await?;
    let cancel = runtime.closed();
    let listener = if config.service_port.is_none() {
        Some(TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?)
    } else {
        None
    };
    let port = listener
        .as_ref()
        .map(|s| s.local_addr().map(|a| a.port()))
        .transpose()?;
    println!(
        "{}",
        serde_json::json!({"ready":true,"protocol":bridge_vnt::PROTOCOL,"local_port":port})
    );
    let node = runtime.clone();
    let stop = cancel.clone();
    let mut serving = tokio::spawn(async move {
        let slots = Arc::new(Semaphore::new(16));
        let mut jobs = tokio::task::JoinSet::new();
        loop {
            let incoming = async {
                if let Some(listener) = &listener {
                    let (socket, _) = listener.accept().await?;
                    Ok::<_, anyhow::Error>((Some(socket), None))
                } else {
                    Ok((None, Some(node.accept().await?)))
                }
            };
            let incoming = tokio::select! {_=stop.cancelled()=>break,result=incoming=>result};
            let Ok((local, remote)) = incoming else {
                tokio::time::sleep(Duration::from_millis(100)).await;
                continue;
            };
            while jobs.try_join_next().is_some() {}
            let Ok(permit) = slots.clone().try_acquire_owned() else {
                continue;
            };
            let runtime = node.clone();
            let cancel = stop.clone();
            let scope = scope.clone();
            let generation = generation.clone();
            let local_credential = local_credential.clone();
            jobs.spawn(async move {
                let _permit = permit;
                let work = async {
                    match (local, remote) {
                        (Some(mut local), None) => {
                            let mut credential = [0; 43];
                            tokio::time::timeout(
                                Duration::from_secs(2),
                                local.read_exact(&mut credential),
                            )
                            .await??;
                            ensure!(
                                bool::from(credential.ct_eq(local_credential.as_bytes())),
                                "local connection denied"
                            );
                            let mut remote = runtime.open().await?;
                            tokio::io::copy_bidirectional(&mut local, &mut remote).await?;
                            let _ = remote.shutdown().await;
                        }
                        (None, Some(remote)) => {
                            let local = TcpStream::connect((
                                Ipv4Addr::LOCALHOST,
                                config.service_port.context("missing ingress")?,
                            ))
                            .await?;
                            local.set_nodelay(true)?;
                            serve(
                                remote,
                                local,
                                path,
                                protocol,
                                &scope,
                                &generation,
                                &local_credential,
                            )
                            .await?;
                        }
                        _ => unreachable!(),
                    }
                    Ok::<_, anyhow::Error>(())
                };
                tokio::select! {_=cancel.cancelled()=>{},_=work=>{}}
            });
        }
        jobs.abort_all();
        while jobs.join_next().await.is_some() {}
    });
    let mut stats = tokio::time::interval(Duration::from_secs(1));
    let mut b = [0; 1];
    loop {
        tokio::select! {
            _=input.read(&mut b)=>break,
            _=cancel.cancelled()=>break,
            _=&mut serving=>break,
            _=stats.tick()=>println!("{}",serde_json::json!({"status":runtime.status()})),
        }
    }
    runtime.close();
    if !serving.is_finished() {
        let _ = serving.await;
    }
    Ok(())
}

async fn start(settings: Settings, responder: bool) -> Result<Runtime> {
    #[cfg(feature = "test-fixture")]
    if let Ok(fingerprint) = std::env::var("BRIDGE_VNT_TEST_CERT_SHA256") {
        return Runtime::start_fixture(settings, &fingerprint).await;
    }
    if responder {
        Runtime::start_with_probe(settings, ProbeRole::Responder).await
    } else {
        Runtime::start(settings).await
    }
}

fn socket_config() -> WebSocketConfig {
    WebSocketConfig::default()
        .read_buffer_size(32768)
        .write_buffer_size(0)
        .max_write_buffer_size(2 * 32819)
        .max_message_size(Some(32818))
        .max_frame_size(Some(32818))
}

async fn serve(
    stream: bridge_vnt::ReliableStream,
    local: TcpStream,
    path: &str,
    protocol: &str,
    scope: &str,
    generation: &str,
    credential: &str,
) -> Result<()> {
    let port = local.peer_addr()?.port();
    let mut request = format!("ws://127.0.0.1:{port}{path}").into_client_request()?;
    let headers = request.headers_mut();
    headers.insert("Sec-WebSocket-Protocol", protocol.parse()?);
    headers.insert("X-Bridge-Scope", scope.parse()?);
    headers.insert("X-Bridge-Generation", generation.parse()?);
    let mut secret: tokio_tungstenite::tungstenite::http::HeaderValue = credential.parse()?;
    secret.set_sensitive(true);
    headers.insert("X-Bridge-Local", secret);
    let (mut remote, mut local) = tokio::time::timeout(Duration::from_secs(15), async {
        let (local, local_response) =
            client_async_with_config(request, local, Some(socket_config())).await?;
        ensure!(
            local_response
                .headers()
                .get("Sec-WebSocket-Protocol")
                .and_then(|value| value.to_str().ok())
                == Some(protocol),
            "local protocol rejected"
        );
        #[allow(clippy::result_large_err)]
        let accept = |request: &Request, mut response: Response| {
            if request.uri().path() != path
                || request.uri().query().is_some()
                || request.headers().contains_key("Origin")
                || request
                    .headers()
                    .get("Sec-WebSocket-Protocol")
                    .and_then(|value| value.to_str().ok())
                    != Some(protocol)
            {
                let mut error =
                    tokio_tungstenite::tungstenite::handshake::server::ErrorResponse::new(None);
                *error.status_mut() = tokio_tungstenite::tungstenite::http::StatusCode::FORBIDDEN;
                return Err(error);
            }
            response.headers_mut().insert(
                "Sec-WebSocket-Protocol",
                protocol.parse().expect("fixed protocol"),
            );
            Ok(response)
        };
        let remote = accept_hdr_async_with_config(stream, accept, Some(socket_config())).await?;
        Ok::<_, anyhow::Error>((remote, local))
    })
    .await??;
    loop {
        let (message, from_local) = tokio::select! {
            message = local.next() => (message, true),
            message = remote.next() => (message, false),
        };
        let Some(message) = message else { break };
        let message = message?;
        let closing = message.is_close();
        if matches!(
            message,
            Message::Text(_) | Message::Binary(_) | Message::Close(_)
        ) {
            tokio::time::timeout(Duration::from_secs(10), async {
                if from_local {
                    remote.send(message).await
                } else {
                    local.send(message).await
                }
            })
            .await??;
        } else if message.is_ping() {
            tokio::time::timeout(Duration::from_secs(5), async {
                if from_local {
                    local.flush().await
                } else {
                    remote.flush().await
                }
            })
            .await??;
        }
        if closing {
            break;
        }
    }
    Ok(())
}
