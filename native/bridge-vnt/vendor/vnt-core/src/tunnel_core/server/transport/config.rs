use crate::context::SharedNetworkAddr;
use crate::protocol::client_message::SharedNodeIdentity;
use crate::protocol::control_message::{RegRequestMsg, RegistrationMode};
use crate::tls::verifier::CertValidationMode;
use anyhow::bail;
use rand::seq::SliceRandom;
use rustp2p_core::socket::LocalInterface;
use std::fmt;
use std::net::SocketAddr;
use std::str::FromStr;
use std::sync::Arc;

// Bridge embeds one transport library per app process. Emit only fixed milestones,
// including before awaits that can be cancelled by the outer route deadline.
type Observer = fn(&'static str, &'static str);
static OBSERVER: std::sync::OnceLock<Observer> = std::sync::OnceLock::new();

pub fn observe_connections(observer: Observer) {
    let _ = OBSERVER.set(observer);
}

pub fn progress(stage: &'static str, state: &'static str) {
    if let Some(observer) = OBSERVER.get() {
        observer(stage, state);
    }
}

#[derive(Debug, Clone)]
pub(crate) struct ConnectRegConfig {
    pub server_addr: ProtocolAddress,
    pub cert_mode: CertValidationMode,
    pub network_code: String,
    pub device_id: String,
    pub identity: SharedNodeIdentity,
    pub ip: SharedNetworkAddr,
    pub key_sign: Option<String>,
    pub ip_variable: bool,
    pub default_interface: Option<LocalInterface>,
    pub managed: Option<crate::context::config::ManagedRegistration>,
    pub client_instance_id: Arc<Vec<u8>>,
}
#[derive(Debug, Clone)]
pub(crate) struct ConnectConfig {
    pub protocol_type: ProtocolType,
    pub server_addr: SocketAddr,
    pub server_domain: String,
    pub wss_url: Option<String>,
    pub headers: SecretHeaders,
    pub cert_mode: CertValidationMode,
    pub default_interface: Option<LocalInterface>,
}
#[derive(Debug, Copy, Clone, Eq, PartialEq, Default)]
pub enum ProtocolType {
    Quic,
    #[default]
    TlsTcp,
    Wss,
    Dynamic,
}
/// Header values never appear in diagnostic formatting.
#[derive(Clone, Default, Eq, PartialEq)]
pub struct SecretHeaders(pub Vec<(String, String)>);
impl fmt::Debug for SecretHeaders {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[redacted]")
    }
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub struct ProtocolAddress {
    pub protocol_type: ProtocolType,
    pub address: String,
    pub headers: SecretHeaders,
}
impl Default for ProtocolAddress {
    fn default() -> Self {
        Self {
            protocol_type: ProtocolType::default(),
            address: "127.0.0.1:29872".to_string(),
            headers: SecretHeaders::default(),
        }
    }
}
impl FromStr for ProtocolAddress {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let (protocol_type, server_addr) = parse_server(s)?;
        Ok(Self {
            protocol_type,
            address: server_addr,
            headers: SecretHeaders::default(),
        })
    }
}
impl fmt::Display for ProtocolAddress {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let prefix = match self.protocol_type {
            ProtocolType::Quic => "quic://",
            ProtocolType::TlsTcp => "tcp://",
            ProtocolType::Wss => "wss://",
            ProtocolType::Dynamic => "dynamic://",
        };
        write!(f, "{}{}", prefix, self.address)
    }
}
pub fn parse_server(val: &str) -> Result<(ProtocolType, String), String> {
    let trimmed = val.trim();
    let lower = trimmed.to_lowercase();
    // 前缀匹配不区分大小写；返回的地址保留原始大小写，
    // 因为 dynamic://http(s):// 的 URL 路径/查询串是区分大小写的
    if lower.starts_with("quic://") {
        return Ok((ProtocolType::Quic, trimmed[7..].to_string()));
    }
    if lower.starts_with("tcp://") {
        return Ok((ProtocolType::TlsTcp, trimmed[6..].to_string()));
    }
    if lower.starts_with("wss://") {
        return Ok((ProtocolType::Wss, trimmed[6..].to_string()));
    }
    if lower.starts_with("dynamic://") {
        return Ok((ProtocolType::Dynamic, trimmed[10..].to_string()));
    }
    if trimmed.contains("://") {
        return Err(format!("Unknown protocol in server address: {}", val));
    }
    Ok((ProtocolType::TlsTcp, trimmed.to_string()))
}
impl ConnectRegConfig {
    pub fn reg_msg_request(
        &self,
        server_id: u32,
        registration_mode: RegistrationMode,
    ) -> RegRequestMsg {
        let identity = self.identity.get();
        RegRequestMsg {
            client_type: crate::protocol::control_message::ClientType::RemoteDesktop,
            network_code: self.network_code.to_string(),
            device_id: self.device_id.to_string(),
            ip: self.ip.get().map(|network| network.ip),
            name: identity.name,
            version: env!("CARGO_PKG_VERSION").to_string(),
            key_sign: self.key_sign.clone(),
            ip_variable: self.ip_variable && self.ip.get().is_none(),
            server_id,
            registration_mode,
            advertised_subnets: identity.advertised_subnets,
            allow_ikev2: false,
            allow_wireguard: false,
            subscription: self
                .managed
                .as_ref()
                .map(|managed| managed.create_registration(&self.network_code, &self.device_id)),
            client_instance_id: self.client_instance_id.as_ref().clone(),
        }
    }
    /// 解析出全部候选服务器地址：动态地址（DNS TXT 记录或 http(s) 接口返回的
    /// 地址列表）与静态地址解析出的每个 IP 对应一个 ConnectConfig，
    /// 调用方逐个尝试连接直到成功。
    pub async fn to_connect_config(&self) -> anyhow::Result<Vec<ConnectConfig>> {
        let server_domains: Vec<(ProtocolType, String)> = match self.server_addr.protocol_type {
            ProtocolType::Dynamic => {
                // 动态发现：默认用 DNS TXT 记录；也支持填入 http(s) 接口，
                // 如 dynamic://https://example.com/servers，响应为换行分隔的
                // 服务器地址列表（每行同样支持 tcp:// quic:// wss:// 前缀）
                let address = &self.server_addr.address;
                let lower_address = address.to_lowercase();
                let entries: Vec<String> = if lower_address.starts_with("http://")
                    || lower_address.starts_with("https://")
                {
                    // HTTP(S) 接口：按返回顺序连接，服务端可自行控制优先级
                    let body = crate::utils::http_get::http_get_text(address).await?;
                    body.lines()
                        .map(str::trim)
                        .filter(|line| !line.is_empty())
                        .map(str::to_string)
                        .collect()
                } else {
                    // DNS TXT 记录的顺序无意义，随机化以分散负载
                    let mut txt = crate::utils::dns_query::dns_query_txt(
                        address,
                        vec![],
                        &self.default_interface,
                    )
                    .await?;
                    txt.shuffle(&mut rand::rng());
                    txt
                };
                entries
                    .into_iter()
                    .map(|x| {
                        let x = x.to_lowercase();
                        let (protocol_type, domain) = parse_dynamic_txt(&x);
                        (protocol_type, domain.to_owned())
                    })
                    .collect()
            }
            v => vec![(v, self.server_addr.address.to_string())],
        };

        let mut connect_configs = Vec::new();
        for (protocol_type, server_domain) in server_domains {
            // Retain the complete WSS path independently of DNS/SNI. Never accept
            // credentials in a URL, including query strings or userinfo.
            let wss_url = if protocol_type == ProtocolType::Wss {
                let url = url::Url::parse(&format!("wss://{server_domain}"))?;
                anyhow::ensure!(
                    url.username().is_empty()
                        && url.password().is_none()
                        && url.query().is_none()
                        && url.fragment().is_none(),
                    "invalid WSS URL"
                );
                Some(url)
            } else {
                None
            };
            let authority = wss_url.as_ref().map(|url| {
                let host = url.host_str().unwrap_or_default();
                format!("{}:{}", host, url.port_or_known_default().unwrap_or(443))
            });
            let (host, port) = match crate::utils::addr::split_host_port(
                authority.as_deref().unwrap_or(&server_domain),
            ) {
                Ok(v) => v,
                Err(error) => {
                    log::warn!("invalid server address {server_domain:?}: {error:#}");
                    continue;
                }
            };
            progress("vnt.dns", "start");
            let addrs = match crate::utils::dns_query::dns_query_all(
                host,
                &vec![],
                &self.default_interface,
            )
            .await
            {
                Ok(addrs) => {
                    progress("vnt.dns", if addrs.is_empty() { "empty" } else { "success" });
                    if addrs.iter().any(|address| address.is_ipv4()) {
                        progress("vnt.dns", "ipv4");
                    }
                    if addrs.iter().any(|address| address.is_ipv6()) {
                        progress("vnt.dns", "ipv6");
                    }
                    addrs
                }
                Err(error) => {
                    progress("vnt.dns", "failed");
                    log::warn!("DNS query failed for {host:?}: {error:#}");
                    continue;
                }
            };
            connect_configs.extend(addrs.into_iter().map(|ip| ConnectConfig {
                protocol_type,
                server_addr: SocketAddr::new(ip, port),
                server_domain: host.to_owned(),
                wss_url: wss_url.as_ref().map(ToString::to_string),
                headers: self.server_addr.headers.clone(),
                cert_mode: self.cert_mode.clone(),
                default_interface: self.default_interface.clone(),
            }));
        }
        prefer_ipv4(&mut connect_configs, |candidate| {
            candidate.server_addr().is_ipv4()
        });
        if connect_configs.is_empty() {
            bail!(
                "no server address resolved for {}",
                self.server_addr.address
            );
        }
        Ok(connect_configs)
    }
}
fn prefer_ipv4<T>(candidates: &mut [T], mut is_ipv4: impl FnMut(&T) -> bool) {
    candidates.sort_by_key(|candidate| !is_ipv4(candidate));
}
/// 解析动态 DNS TXT 记录中的协议前缀。
/// wss:// 映射到 Wss，以使用 WebSocket 握手与帧格式。
fn parse_dynamic_txt(txt: &str) -> (ProtocolType, &str) {
    if let Some(v) = txt.strip_prefix("udp://") {
        (ProtocolType::Quic, v)
    } else if let Some(v) = txt.strip_prefix("quic://") {
        (ProtocolType::Quic, v)
    } else if let Some(v) = txt.strip_prefix("tcp://") {
        (ProtocolType::TlsTcp, v)
    } else if let Some(v) = txt.strip_prefix("ws://") {
        (ProtocolType::TlsTcp, v)
    } else if let Some(v) = txt.strip_prefix("wss://") {
        (ProtocolType::Wss, v)
    } else {
        (ProtocolType::TlsTcp, txt)
    }
}
impl ConnectConfig {
    pub fn server_addr(&self) -> SocketAddr {
        self.server_addr
    }
    pub fn server_name(&self) -> &String {
        &self.server_domain
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

    #[test]
    fn resolved_candidates_keep_ipv4_before_ipv6_without_reordering_families() {
        let mut addresses = vec![
            IpAddr::V6("2001:db8::1".parse::<Ipv6Addr>().unwrap()),
            IpAddr::V4(Ipv4Addr::new(198, 51, 100, 1)),
            IpAddr::V6("2001:db8::2".parse::<Ipv6Addr>().unwrap()),
            IpAddr::V4(Ipv4Addr::new(198, 51, 100, 2)),
        ];

        prefer_ipv4(&mut addresses, IpAddr::is_ipv4);

        assert_eq!(
            addresses,
            vec![
                IpAddr::V4(Ipv4Addr::new(198, 51, 100, 1)),
                IpAddr::V4(Ipv4Addr::new(198, 51, 100, 2)),
                IpAddr::V6("2001:db8::1".parse::<Ipv6Addr>().unwrap()),
                IpAddr::V6("2001:db8::2".parse::<Ipv6Addr>().unwrap()),
            ]
        );
    }

    #[test]
    fn registration_request_reads_latest_shared_ip_and_identity() {
        let initial_ip = Ipv4Addr::new(10, 26, 0, 2);
        let updated_ip = Ipv4Addr::new(10, 26, 0, 9);
        let shared_ip = SharedNetworkAddr::default();
        shared_ip.set(crate::context::NetworkAddr {
            ip: initial_ip,
            gateway: None,
            prefix_len: 24,
            broadcast: Ipv4Addr::new(10, 26, 0, 255),
        });
        let shared_identity =
            SharedNodeIdentity::new(crate::protocol::client_message::NodeIdentityTemplate {
                name: "device".to_string(),
                version: "test".to_string(),
                network_code: "test".to_string(),
                advertised_subnets: Vec::new(),
            });
        let config = ConnectRegConfig {
            server_addr: ProtocolAddress::default(),
            cert_mode: CertValidationMode::default(),
            network_code: "test".to_string(),
            device_id: "device".to_string(),
            identity: shared_identity.clone(),
            ip: shared_ip.clone(),
            key_sign: None,
            ip_variable: true,
            default_interface: None,
            managed: None,
            client_instance_id: Arc::new(vec![1; 32]),
        };

        assert_eq!(
            config.reg_msg_request(0, RegistrationMode::Normal).ip,
            Some(initial_ip)
        );
        shared_ip.set(crate::context::NetworkAddr {
            ip: updated_ip,
            gateway: None,
            prefix_len: 24,
            broadcast: Ipv4Addr::new(10, 26, 0, 255),
        });
        shared_identity.set(crate::protocol::client_message::NodeIdentityTemplate {
            name: "renamed".to_string(),
            version: "test".to_string(),
            network_code: "test".to_string(),
            advertised_subnets: Vec::new(),
        });
        let request = config.reg_msg_request(0, RegistrationMode::Normal);
        assert_eq!(
            request.client_type,
            crate::protocol::control_message::ClientType::RemoteDesktop
        );
        assert!(
            !request.allow_ikev2
                && !request.allow_wireguard
                && request.advertised_subnets.is_empty()
        );
        assert!(!request.ip_variable);

        assert_eq!(request.ip, Some(updated_ip));
        assert_eq!(request.name, "renamed");
    }

    /// 动态 DNS TXT 记录中的 wss:// 必须映射为 Wss，
    /// 其余前缀维持原有映射不变
    #[test]
    fn test_parse_dynamic_txt() {
        assert_eq!(
            parse_dynamic_txt("wss://example.com:443"),
            (ProtocolType::Wss, "example.com:443")
        );
        assert_eq!(
            parse_dynamic_txt("quic://example.com:29872"),
            (ProtocolType::Quic, "example.com:29872")
        );
        assert_eq!(
            parse_dynamic_txt("udp://example.com:29872"),
            (ProtocolType::Quic, "example.com:29872")
        );
        assert_eq!(
            parse_dynamic_txt("tcp://example.com:29872"),
            (ProtocolType::TlsTcp, "example.com:29872")
        );
        assert_eq!(
            parse_dynamic_txt("ws://example.com:80"),
            (ProtocolType::TlsTcp, "example.com:80")
        );
        assert_eq!(
            parse_dynamic_txt("example.com:29872"),
            (ProtocolType::TlsTcp, "example.com:29872")
        );
    }

    /// 协议前缀不区分大小写，但 dynamic://http(s):// 的 URL 地址必须保留
    /// 原始大小写（路径/查询串区分大小写）
    #[test]
    fn test_parse_server_preserves_url_case() {
        assert_eq!(
            parse_server("dynamic://HTTPS://Example.com/API/GetServers?token=AbC"),
            Ok((
                ProtocolType::Dynamic,
                "HTTPS://Example.com/API/GetServers?token=AbC".to_string()
            ))
        );
        assert_eq!(
            parse_server("DYNAMIC://http://127.0.0.1:8080/servers"),
            Ok((
                ProtocolType::Dynamic,
                "http://127.0.0.1:8080/servers".to_string()
            ))
        );
        assert_eq!(
            parse_server("TCP://Example.com:29872"),
            Ok((ProtocolType::TlsTcp, "Example.com:29872".to_string()))
        );
    }
}
