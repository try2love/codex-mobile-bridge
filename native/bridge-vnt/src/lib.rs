//! One application-only VNT transport per Bridge authority scope.
//! Authentication and permission decisions remain with Bridge above this layer.
pub mod notice;
mod probe;
use anyhow::{Context, Result, bail, ensure};
pub use probe::{PROBE_POLICY, ProbeRole};
use serde::{Deserialize, Serialize};
use std::{
    net::Ipv4Addr,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio_util::sync::CancellationToken;
use vnt_core::{
    api::VntApi,
    application::{ApplicationConnection, ApplicationEndpoint, Incoming, RecvStream, SendStream},
    context::config::{Config, ProbeControl},
    log_manager::InstanceLog,
    network_info::RuntimeChangeManager,
    tls::verifier::CertValidationMode,
    tunnel_core::server::transport::config::{ProtocolAddress, SecretHeaders, progress},
};
pub use vnt_core::tunnel_core::server::transport::config::observe_connections;

pub const PROTOCOL: &str = "vnt-v1";
pub const MOBILE_SERVICE: &str = "bridge.mobile.v1";
pub const WEB_SERVICE: &str = "bridge.web.v1";
pub const REMOTE_DESKTOP_SERVICE: &str = "bridge.remote-desktop.v1";
pub type ReliableStream = tokio::io::Join<RecvStream, SendStream>;
// Allow a stalled first IP family (10s) to fail before the next address-family
// candidate is cancelled by the waiting application stream.
const PEER_STARTUP_TIMEOUT: Duration = Duration::from_secs(25);

/// Supplied only by an authenticated Bridge session response. Intentionally no Debug.
#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    pub scope_id: String,
    pub generation: u64,
    pub role: String,
    pub node: String,
    pub peer: String,
    pub group: String,
    pub secret: String,
    pub server: String,
    pub credential: String,
    pub service: String,
}
impl Settings {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.scope_id.len() <= 64 && !self.scope_id.is_empty() && self.generation > 0,
            "invalid scope"
        );
        ensure!(
            (self.role == "gateway" || self.role == "mobile") && self.service == MOBILE_SERVICE
                || (self.role == "gateway" || self.role == "web") && self.service == WEB_SERVICE,
            "service disabled"
        );
        ensure!(
            self.group.len() >= 16
                && self.group.len() <= 32
                && self.group.bytes().all(|b| b.is_ascii_alphanumeric()),
            "invalid group"
        );
        ensure!(
            self.secret.len() >= 32
                && self.secret.len() <= 128
                && self.credential.len() >= 32
                && self.credential.len() <= 4096,
            "invalid credentials"
        );
        let node: vnt_core::connection_id::ConnectionId = self.node.parse()?;
        let peer: vnt_core::connection_id::ConnectionId = self.peer.parse()?;
        ensure!(node != peer, "invalid peer");
        let url = url::Url::parse(&self.server).context("invalid server")?;
        ensure!(
            url.scheme() == "wss"
                && url.host_str().is_some()
                && url.username().is_empty()
                && url.password().is_none()
                && url.query().is_none()
                && url.fragment().is_none()
                && url.path() == "/v1/transport/connect",
            "invalid server"
        );
        Ok(())
    }
    fn hello(&self) -> Hello {
        Hello {
            protocol: PROTOCOL.into(),
            scope_id: self.scope_id.clone(),
            generation: self.generation,
            role: self.role.clone(),
            node: self.node.clone(),
            service: self.service.clone(),
        }
    }
    fn verify_peer(&self, peer: &Hello) -> Result<()> {
        let role = if self.role == "gateway" {
            if self.service == MOBILE_SERVICE {
                "mobile"
            } else {
                "web"
            }
        } else {
            "gateway"
        };
        ensure!(
            peer.protocol == PROTOCOL
                && peer.scope_id == self.scope_id
                && peer.generation == self.generation
                && peer.node == self.peer
                && peer.role == role
                && peer.service == self.service,
            "peer scope rejected"
        );
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Hello {
    protocol: String,
    scope_id: String,
    generation: u64,
    role: String,
    node: String,
    service: String,
}

#[derive(Clone, Debug, Serialize, Default)]
pub struct Status {
    pub path: String,
    pub connected: bool,
    pub direct_sent: u64,
    pub direct_received: u64,
    pub relay_sent: u64,
    pub relay_received: u64,
}

struct Inner {
    settings: Settings,
    api: VntApi,
    endpoint: ApplicationEndpoint,
    peer: Ipv4Addr,
    cancel: CancellationToken,
    connection: Mutex<Option<ApplicationConnection>>,
    probe_control: Option<ProbeControl>,
}
impl Drop for Inner {
    fn drop(&mut self) {
        self.endpoint.close();
        self.cancel.cancel();
    }
}

#[derive(Clone)]
pub struct Runtime(Arc<Inner>);
impl Runtime {
    pub async fn start(settings: Settings) -> Result<Self> {
        Self::start_verified(settings, CertValidationMode::Standard, |config| {
            config.no_punch = true;
            Ok(())
        })
        .await
    }
    pub async fn start_with_probe(settings: Settings, role: ProbeRole) -> Result<Self> {
        let control = probe::control(&settings, role)?;
        Self::start_verified(settings, CertValidationMode::Standard, move |config| {
            config.probe_control = Some(control);
            Ok(())
        })
        .await
    }
    #[cfg(feature = "test-fixture")]
    pub async fn start_fixture(settings: Settings, fingerprint: &str) -> Result<Self> {
        use anyhow::anyhow;
        let url = url::Url::parse(&settings.server)?;
        ensure!(
            url.host_str() == Some("127.0.0.1"),
            "fixture requires IPv4 loopback"
        );
        let verification = format!("finger:{fingerprint}")
            .parse()
            .map_err(|_| anyhow!("invalid fixture fingerprint"))?;
        ensure!(
            matches!(verification, CertValidationMode::VerifyFingerprint(_)),
            "fixture requires a certificate pin"
        );
        let listening = settings.role == "gateway";
        Self::start_verified(settings, verification, move |config| {
            config.no_punch = true;
            if let Ok(port) = std::env::var("BRIDGE_VNT_TEST_DIRECT_PORT") {
                let port: u16 = port.parse()?;
                ensure!(port >= 1024, "invalid fixture port");
                if listening {
                    config.tunnel_addr = vec![(Ipv4Addr::LOCALHOST, port).into()];
                } else {
                    config
                        .peer_address
                        .push(format!("tcp://127.0.0.1:{port}").parse()?);
                }
            }
            Ok(())
        })
        .await
    }
    async fn start_verified(
        settings: Settings,
        verification: CertValidationMode,
        configure: impl FnOnce(&mut Config) -> Result<()>,
    ) -> Result<Self> {
        settings.validate()?;
        // Explicit core provider also works when a host uses aws-lc for its HTTPS stack.
        let _ = rustls::crypto::ring::default_provider().install_default();
        let mut server: ProtocolAddress = settings
            .server
            .parse()
            .map_err(|_| anyhow::anyhow!("invalid server"))?;
        server.headers = SecretHeaders(vec![
            (
                "Authorization".into(),
                format!("Bearer {}", settings.credential),
            ),
            ("X-Bridge-Scope".into(), settings.scope_id.clone()),
            (
                "X-Bridge-Generation".into(),
                settings.generation.to_string(),
            ),
            ("X-Bridge-Role".into(), settings.role.clone()),
        ]);
        let mut config = Config {
            server_addr: vec![server],
            cert_mode: verification,
            network_code: settings.group.clone(),
            device_id: settings.node.clone(),
            connection_id: Some(settings.node.parse()?),
            password: Some(settings.secret.clone()),
            ..Default::default()
        };
        configure(&mut config)?;
        Self::with_config(settings, config).await
    }
    async fn with_config(settings: Settings, config: Config) -> Result<Self> {
        let probe_control = config.probe_control.clone();
        let mut manager =
            RuntimeChangeManager::new(config, None, Arc::new(InstanceLog::new("bridge-vnt")))
                .await?;
        manager.wait_network_ready().await?;
        let api = manager.api().context("runtime unavailable")?;
        let endpoint = api.application_endpoint().context("endpoint unavailable")?;
        let peer = settings
            .peer
            .parse::<vnt_core::connection_id::ConnectionId>()?
            .transport_key();
        let cancel = CancellationToken::new();
        let stopped = cancel.clone();
        tokio::spawn(async move {
            stopped.cancelled().await;
            manager.stop().await;
        });
        Ok(Self(Arc::new(Inner {
            settings,
            api,
            endpoint,
            peer,
            cancel,
            connection: Mutex::new(None),
            probe_control,
        })))
    }
    /// Only an authorized phone business session may activate an initiator.
    pub fn enable_probes(&self, activity: CancellationToken) {
        if let Some(control) = &self.0.probe_control {
            control.enable(activity);
        }
    }
    pub fn close(&self) {
        self.0.endpoint.close();
        self.0.cancel.cancel();
    }
    pub fn closed(&self) -> CancellationToken {
        self.0.cancel.clone()
    }
    pub fn status(&self) -> Status {
        let connected = !self.0.cancel.is_cancelled()
            && self
                .0
                .connection
                .lock()
                .unwrap()
                .as_ref()
                .is_some_and(|c| c.close_reason().is_none());
        let mut status = Status {
            connected,
            path: if !connected {
                "disconnected"
            } else if self.0.api.is_direct(&self.0.peer) {
                "p2p"
            } else {
                "relay"
            }
            .into(),
            ..Default::default()
        };
        if let Some(t) = self.0.api.traffic_info(&self.0.peer) {
            status.direct_sent = t.direct_tx_bytes;
            status.direct_received = t.direct_rx_bytes;
            status.relay_sent = t.relay_tx_bytes;
            status.relay_received = t.relay_rx_bytes;
        }
        status
    }
    async fn handshake(&self, send: &mut SendStream, recv: &mut RecvStream) -> Result<()> {
        let hello = serde_json::to_vec(&self.0.settings.hello())?;
        tokio::time::timeout(Duration::from_secs(10), async {
            send.write_all(&(hello.len() as u32).to_be_bytes()).await?;
            send.write_all(&hello).await?;
            let mut size = [0; 4];
            recv.read_exact(&mut size).await?;
            let size = u32::from_be_bytes(size) as usize;
            ensure!(size <= 1024, "invalid service header");
            let mut raw = vec![0; size];
            recv.read_exact(&mut raw).await?;
            self.0.settings.verify_peer(&serde_json::from_slice(&raw)?)
        })
        .await
        .context("service handshake timed out")?
    }
    /// Opening never retries a stream after it has carried application bytes.
    pub async fn open(&self) -> Result<ReliableStream> {
        ensure!(!self.0.cancel.is_cancelled(), "transport closed");
        let existing = self
            .0
            .connection
            .lock()
            .unwrap()
            .clone()
            .filter(|c| c.close_reason().is_none());
        let conn = match existing {
            Some(c) => c,
            None => tokio::time::timeout(PEER_STARTUP_TIMEOUT, async {
                // Registration may finish before the authenticated peer list.
                // Starting QUIC early drops its first flight and incurs PTO.
                while !self.0.api.is_direct(&self.0.peer)
                    && !self.0.api.server_node_list().iter().any(|server| server.connected
                        && server.client_map.get(&self.0.peer).is_some_and(|peer| peer.online))
                {
                    tokio::select! {
                        _ = self.0.cancel.cancelled() => bail!("transport closed"),
                        _ = tokio::time::sleep(Duration::from_millis(20)) => {},
                    }
                }
                progress("vnt.quic", "start");
                self.0.endpoint.connect(self.0.peer).await
                    .inspect_err(|_| progress("vnt.quic", "failed"))
            }).await.inspect_err(|_| progress("vnt.stream", "timeout"))
                .context("peer route or connection timed out")??,
        };
        progress("vnt.quic", "connected");
        let (mut send, mut recv) = conn.open_bi().await?;
        progress("vnt.service", "start");
        self.handshake(&mut send, &mut recv).await
            .inspect_err(|_| progress("vnt.service", "failed"))?;
        progress("vnt.service", "success");
        *self.0.connection.lock().unwrap() = Some(conn);
        Ok(tokio::io::join(recv, send))
    }
    pub async fn accept(&self) -> Result<ReliableStream> {
        // A restarted caller can arrive while the previous QUIC connection
        // still awaits its idle timeout. Accept both a new call and a new stream.
        async fn accept_new(
            incoming: Option<Incoming>,
        ) -> Result<(ApplicationConnection, SendStream, RecvStream)> {
            let incoming = incoming.context("transport closed")?;
            tokio::time::timeout(Duration::from_secs(10), async {
                let conn = incoming.await?;
                let (send, recv) = conn.accept_bi().await?;
                Ok((conn, send, recv))
            })
            .await
            .context("incoming stream timed out")?
        }
        let existing = self
            .0
            .connection
            .lock()
            .unwrap()
            .clone()
            .filter(|c| c.close_reason().is_none());
        let (conn, mut send, mut recv) = match existing {
            Some(c) => tokio::select! {
                // Select the incoming handle first: accepting its handshake is
                // not cancel-safe after consuming it from Quinn's queue.
                incoming = self.0.endpoint.incoming() => accept_new(incoming).await?,
                pair = c.accept_bi() => {
                    let (send, recv) = pair?;
                    (c, send, recv)
                }
            },
            None => accept_new(self.0.endpoint.incoming().await).await?,
        };
        ensure!(
            conn.remote_address().ip() == std::net::IpAddr::V4(self.0.peer),
            "unexpected peer"
        );
        if let Err(e) = self.handshake(&mut send, &mut recv).await {
            conn.close(1u32.into(), b"scope rejected");
            return Err(e);
        }
        *self.0.connection.lock().unwrap() = Some(conn);
        Ok(tokio::io::join(recv, send))
    }
    /// Reserved for a separately authorized remote-desktop service; disabled now.
    pub async fn send_datagram(&self, _bytes: bytes::Bytes) -> Result<()> {
        bail!("service disabled")
    }
    pub async fn read_datagram(&self) -> Result<bytes::Bytes> {
        bail!("service disabled")
    }
}

#[cfg(test)]
mod tests {
    use super::PEER_STARTUP_TIMEOUT;
    use std::time::Duration;

    #[test]
    fn peer_startup_budget_covers_two_sequential_address_attempts() {
        assert!(PEER_STARTUP_TIMEOUT >= Duration::from_secs(25));
    }
}
