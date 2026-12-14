use crate::protocol::transmission::TransmissionBytes;
use crate::tunnel_core::server::transport::config::{ConnectConfig, progress};
use anyhow::{Context, bail};
use bytes::Bytes;
use futures::{SinkExt, StreamExt};
use std::sync::Arc;
use tokio::io::AsyncWriteExt;
use tokio::net::TcpStream;
use tokio_rustls::{TlsConnector, client::TlsStream};
use tokio_tungstenite::{
    WebSocketStream, client_async_with_config,
    tungstenite::{
        Message,
        client::IntoClientRequest,
        http::{HeaderName, HeaderValue},
        protocol::WebSocketConfig,
    },
};

type WssStream = WebSocketStream<TlsStream<TcpStream>>;

#[derive(Default)]
pub struct WssTransport {
    stream: Option<WssStream>,
}

impl WssTransport {
    pub fn new() -> Self {
        Default::default()
    }
    pub fn disconnect(&mut self) {
        self.stream = None;
    }
    pub async fn graceful_disconnect(&mut self) {
        if let Some(mut stream) = self.stream.take() {
            // Close the WebSocket protocol first, then explicitly shut down
            // rustls so the peer receives TLS close_notify as well.
            let _ = stream.close(None).await;
            let _ = stream.get_mut().shutdown().await;
        }
    }
    pub async fn connect(&mut self, config: &ConnectConfig) -> anyhow::Result<()> {
        if self.stream.is_some() {
            bail!("Already connected");
        }
        let stream = connect_wss(config).await?;
        self.stream = Some(stream);
        Ok(())
    }
    pub async fn send(&mut self, buf: Bytes) -> anyhow::Result<()> {
        let Some(framed) = self.stream.as_mut() else {
            bail!("Not connected");
        };
        framed
            .send(Message::Binary(buf))
            .await
            .context("send to server failed")
    }
    pub async fn next(&mut self) -> anyhow::Result<TransmissionBytes> {
        let Some(framed) = self.stream.as_mut() else {
            bail!("Not connected");
        };
        loop {
            let message = framed
                .next()
                .await
                .context("EOF")?
                .context("receive from server failed")?;
            match message {
                Message::Binary(buf) => {
                    return Ok(TransmissionBytes::from(buf));
                }
                Message::Close(_) => {
                    bail!("Disconnected");
                }
                _ => {
                    continue;
                }
            }
        }
    }
}

pub async fn connect_wss(config: &ConnectConfig) -> anyhow::Result<WssStream> {
    let server_addr = config.server_addr();
    let server_name = config.server_name().clone();

    let rustls_config = config.cert_mode.create_tls_client_config()
        .inspect_err(|_| progress("vnt.tls", "configuration"))?;
    let connector = TlsConnector::from(Arc::new(rustls_config));

    progress("vnt.tcp", if server_addr.is_ipv6() { "ipv6" } else { "ipv4" });
    let tcp_stream =
        crate::utils::socket::connect_tcp(server_addr, config.default_interface.as_ref())
            .await
            .inspect_err(|error| progress("vnt.tcp", match error.kind() {
                std::io::ErrorKind::ConnectionRefused => "refused",
                std::io::ErrorKind::TimedOut => "timeout",
                std::io::ErrorKind::NetworkUnreachable | std::io::ErrorKind::HostUnreachable => "unreachable",
                _ => "failed",
            }))
            .context("Failed to establish underlying TCP connection")?;
    progress("vnt.tcp", "success");
    if let Err(e) = tcp_stream.set_nodelay(true) {
        log::error!("Failed to set TCP_NODELAY: {}", e);
    }
    let url = config
        .wss_url
        .clone()
        .unwrap_or_else(|| wss_url(&server_name, server_addr.port()));
    let mut request = url.into_client_request()?;
    for (name, value) in &config.headers.0 {
        let mut value = HeaderValue::from_str(value)?;
        value.set_sensitive(true);
        request
            .headers_mut()
            .insert(HeaderName::from_bytes(name.as_bytes())?, value);
    }

    let dns_name = server_name
        .try_into()
        .context("Invalid server name for TLS")?;

    progress("vnt.tls", "start");
    let tls_stream = connector
        .connect(dns_name, tcp_stream)
        .await
        .inspect_err(|_| progress("vnt.tls", "failed"))
        .context("Failed to perform TLS handshake")?;

    progress("vnt.tls", "success");
    progress("vnt.wss", "start");
    let (ws_stream, _response) = client_async_with_config(
        request,
        tls_stream,
        Some(
            WebSocketConfig::default()
                .max_message_size(Some(65536))
                .max_frame_size(Some(65536)),
        ),
    )
    .await
    .inspect_err(|error| {
        let state = match error {
            tokio_tungstenite::tungstenite::Error::Http(response) => match response.status().as_u16() {
                401 => "http_401",
                403 => "http_403",
                429 => "http_429",
                500..=599 => "http_5xx",
                _ => "http_other",
            },
            _ => "failed",
        };
        progress("vnt.wss", state);
    })
    .context("Failed to perform WebSocket handshake")?;

    progress("vnt.wss", "success");
    Ok(ws_stream)
}

/// Build the WebSocket URL authority from the configured server name.
///
/// `ConnectConfig::server_name` intentionally stores IPv6 literals without
/// brackets so it can be used as a TLS `ServerName`. URLs, however, require
/// brackets around an IPv6 host and must include the configured port.
fn wss_url(server_name: &str, port: u16) -> String {
    let host = if server_name.contains(':') {
        format!("[{server_name}]")
    } else {
        server_name.to_owned()
    };
    format!("wss://{host}:{port}")
}

#[cfg(test)]
mod tests {
    use super::wss_url;

    #[test]
    fn url_preserves_port_and_brackets_ipv6_literal() {
        assert_eq!(wss_url("example.com", 8443), "wss://example.com:8443");
        assert_eq!(wss_url("192.0.2.1", 8443), "wss://192.0.2.1:8443");
        assert_eq!(wss_url("2001:db8::1", 8443), "wss://[2001:db8::1]:8443");
    }
}
