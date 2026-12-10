use crate::context::config::{Config, punch_model_for};
use crate::context::nat::{MyNatInfo, PunchBackoff};
use crate::protocol::client_message::PunchInfo;
use crate::protocol::control_message::{
    ClientSimpleInfo, ClientSimpleInfoList, ClientType, SubscriptionConfigEnvelope,
};
use crate::tunnel_core::p2p::node_info::NodeInfoMap;
use crate::tunnel_core::p2p::route_table::RouteTable;
use crate::tunnel_core::server::transport::config::ProtocolAddress;
use ipnet::Ipv4Net;
use parking_lot::{Mutex, RwLock};
use rustp2p_core::nat::NatInfo;
use rustp2p_core::route_table::RouteKey;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, VecDeque};
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
#[derive(Default)]
struct PingStats {
    sent: u64,
    received: u64,
}

#[derive(Default)]
struct TrafficCounter {
    tx_bytes: u64,
    rx_bytes: u64,
    direct_tx_bytes: u64,
    direct_rx_bytes: u64,
    relay_tx_bytes: u64,
    relay_rx_bytes: u64,
}

#[derive(Clone, Default)]
pub struct TrafficStats {
    inner: Arc<RwLock<HashMap<Ipv4Addr, Arc<Mutex<TrafficCounter>>>>>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TrafficInfo {
    pub ip: Ipv4Addr,
    pub tx_bytes: u64,
    pub rx_bytes: u64,
    pub direct_tx_bytes: u64,
    pub direct_rx_bytes: u64,
    pub relay_tx_bytes: u64,
    pub relay_rx_bytes: u64,
}

impl TrafficStats {
    fn get_or_create(&self, ip: Ipv4Addr) -> Arc<Mutex<TrafficCounter>> {
        {
            let read = self.inner.read();
            if let Some(counter) = read.get(&ip) {
                return counter.clone();
            }
        }
        let mut write = self.inner.write();
        write
            .entry(ip)
            .or_insert_with(|| Arc::new(Mutex::new(TrafficCounter::default())))
            .clone()
    }

    pub fn record_tx(&self, ip: Ipv4Addr, bytes: u64, direct: bool) {
        let counter = self.get_or_create(ip);
        let mut counter = counter.lock();
        counter.tx_bytes += bytes;
        if direct {
            counter.direct_tx_bytes += bytes
        } else {
            counter.relay_tx_bytes += bytes
        }
    }

    pub fn record_rx(&self, ip: Ipv4Addr, bytes: u64, direct: bool) {
        let counter = self.get_or_create(ip);
        let mut counter = counter.lock();
        counter.rx_bytes += bytes;
        if direct {
            counter.direct_rx_bytes += bytes
        } else {
            counter.relay_rx_bytes += bytes
        }
    }

    pub fn get_traffic_info(&self, ip: &Ipv4Addr) -> Option<TrafficInfo> {
        let read = self.inner.read();
        read.get(ip).map(|counter| {
            let guard = counter.lock();
            TrafficInfo {
                ip: *ip,
                tx_bytes: guard.tx_bytes,
                rx_bytes: guard.rx_bytes,
                direct_tx_bytes: guard.direct_tx_bytes,
                direct_rx_bytes: guard.direct_rx_bytes,
                relay_tx_bytes: guard.relay_tx_bytes,
                relay_rx_bytes: guard.relay_rx_bytes,
            }
        })
    }

    pub fn get_all_traffic_info(&self) -> Vec<TrafficInfo> {
        let read = self.inner.read();
        read.iter()
            .map(|(ip, counter)| {
                let guard = counter.lock();
                TrafficInfo {
                    ip: *ip,
                    tx_bytes: guard.tx_bytes,
                    rx_bytes: guard.rx_bytes,
                    direct_tx_bytes: guard.direct_tx_bytes,
                    direct_rx_bytes: guard.direct_rx_bytes,
                    relay_tx_bytes: guard.relay_tx_bytes,
                    relay_rx_bytes: guard.relay_rx_bytes,
                }
            })
            .collect()
    }

    pub fn reset(&self, ip: &Ipv4Addr) {
        let read = self.inner.read();
        if let Some(counter) = read.get(ip) {
            *counter.lock() = TrafficCounter::default();
        }
    }

    pub fn reset_all(&self) {
        let read = self.inner.read();
        for counter in read.values() {
            *counter.lock() = TrafficCounter::default();
        }
    }

    pub fn clear(&self) {
        self.inner.write().clear();
    }
}

type PingStatsMap = HashMap<(Ipv4Addr, RouteKey), Arc<Mutex<PingStats>>>;

#[derive(Clone, Default)]
pub struct PacketLossStats {
    inner: Arc<RwLock<PingStatsMap>>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PacketLossInfo {
    pub ip: Ipv4Addr,
    #[serde(skip)]
    pub route_key: Option<RouteKey>,
    pub sent: u64,
    pub received: u64,
    pub loss_rate: f64,
}

impl PacketLossStats {
    fn get_or_create(&self, ip: Ipv4Addr, route_key: RouteKey) -> Arc<Mutex<PingStats>> {
        {
            let read = self.inner.read();
            if let Some(stats) = read.get(&(ip, route_key)) {
                return stats.clone();
            }
        }
        let mut write = self.inner.write();
        write
            .entry((ip, route_key))
            .or_insert_with(|| Arc::new(Mutex::new(PingStats::default())))
            .clone()
    }

    pub fn record_sent(&self, ip: Ipv4Addr, route_key: RouteKey) {
        let stats = self.get_or_create(ip, route_key);
        stats.lock().sent += 1;
    }

    pub fn record_received(&self, ip: Ipv4Addr, route_key: RouteKey) -> f64 {
        let stats = self.get_or_create(ip, route_key);
        let mut guard = stats.lock();
        guard.received += 1;

        // 计算并返回丢包率
        if guard.sent > 0 {
            1.0 - (guard.received as f64 / guard.sent as f64)
        } else {
            0.0
        }
    }

    pub fn get_loss_info(&self, ip: &Ipv4Addr, route_key: &RouteKey) -> Option<PacketLossInfo> {
        let read = self.inner.read();
        read.get(&(*ip, *route_key)).map(|stats| {
            let guard = stats.lock();
            let loss_rate = if guard.sent > 0 {
                1.0 - (guard.received as f64 / guard.sent as f64)
            } else {
                0.0
            };
            PacketLossInfo {
                ip: *ip,
                route_key: Some(*route_key),
                sent: guard.sent,
                received: guard.received,
                loss_rate,
            }
        })
    }

    /// 获取指定 IP 的所有路由的丢包信息
    pub fn get_loss_info_by_ip(&self, ip: &Ipv4Addr) -> Vec<PacketLossInfo> {
        let read = self.inner.read();
        read.iter()
            .filter(|((addr, _), _)| addr == ip)
            .map(|((addr, route_key), stats)| {
                let guard = stats.lock();
                let loss_rate = if guard.sent > 0 {
                    1.0 - (guard.received as f64 / guard.sent as f64)
                } else {
                    0.0
                };
                PacketLossInfo {
                    ip: *addr,
                    route_key: Some(*route_key),
                    sent: guard.sent,
                    received: guard.received,
                    loss_rate,
                }
            })
            .collect()
    }

    /// 获取指定 IP 的聚合丢包信息（所有路由合并）
    pub fn get_aggregated_loss_info(&self, ip: &Ipv4Addr) -> Option<PacketLossInfo> {
        let read = self.inner.read();
        let mut total_sent = 0u64;
        let mut total_received = 0u64;
        let mut found = false;

        for ((addr, _), stats) in read.iter() {
            if addr == ip {
                found = true;
                let guard = stats.lock();
                total_sent += guard.sent;
                total_received += guard.received;
            }
        }

        if found {
            let loss_rate = if total_sent > 0 {
                1.0 - (total_received as f64 / total_sent as f64)
            } else {
                0.0
            };
            Some(PacketLossInfo {
                ip: *ip,
                route_key: None,
                sent: total_sent,
                received: total_received,
                loss_rate,
            })
        } else {
            None
        }
    }

    pub fn get_all_loss_info(&self) -> Vec<PacketLossInfo> {
        let read = self.inner.read();
        read.iter()
            .map(|((ip, route_key), stats)| {
                let guard = stats.lock();
                let loss_rate = if guard.sent > 0 {
                    1.0 - (guard.received as f64 / guard.sent as f64)
                } else {
                    0.0
                };
                PacketLossInfo {
                    ip: *ip,
                    route_key: Some(*route_key),
                    sent: guard.sent,
                    received: guard.received,
                    loss_rate,
                }
            })
            .collect()
    }

    pub fn reset(&self, ip: &Ipv4Addr, route_key: &RouteKey) {
        let read = self.inner.read();
        if let Some(stats) = read.get(&(*ip, *route_key)) {
            *stats.lock() = PingStats::default();
        }
    }

    pub fn remove(&self, ip: &Ipv4Addr, route_key: &RouteKey) {
        let mut write = self.inner.write();
        write.remove(&(*ip, *route_key));
    }

    pub fn remove_batch(&self, keys: &[(Ipv4Addr, RouteKey)]) {
        let mut write = self.inner.write();
        for key in keys {
            write.remove(key);
        }
    }

    pub fn reset_all(&self) {
        let read = self.inner.read();
        for stats in read.values() {
            *stats.lock() = PingStats::default();
        }
    }

    pub fn clear(&self) {
        self.inner.write().clear();
    }
}

pub mod config;
pub(crate) mod nat;

#[derive(Clone, Default)]
pub(crate) struct AppState {
    pub application: Arc<std::sync::OnceLock<crate::application::ApplicationEndpoint>>,
    config: Arc<Mutex<Option<Box<Config>>>>,
    pub(crate) network: SharedNetworkAddr,
    pub(crate) server_info_collection: ServerInfoCollection,
    pub(crate) peer_map: PeerInfoMap,
    pub(crate) route_table: RouteTable,
    pub(crate) node_info_map: NodeInfoMap,
    pub(crate) nat_info: MyNatInfo,
    pub(crate) punch_backoff: PunchBackoff,
    pub(crate) packet_loss_stats: PacketLossStats,
    pub(crate) traffic_stats: TrafficStats,
    p2p_listen_addrs: Arc<Mutex<Vec<TunnelListenAddr>>>,
    pub(crate) managed_config_updates: Arc<Mutex<VecDeque<SubscriptionConfigEnvelope>>>,
    managed_config_hashes: Arc<Mutex<HashMap<u64, Vec<u8>>>>,
    managed_config_notify: Arc<tokio::sync::Notify>,
    managed_config_closed: Arc<AtomicBool>,
}

/// A local P2P transport listener that was successfully bound at startup.
#[derive(Clone, Debug)]
pub struct TunnelListenAddr {
    pub protocol: &'static str,
    pub addr: SocketAddr,
}
#[derive(Debug, Clone, Default)]
pub(crate) struct SharedNetworkAddr {
    inner: Arc<Mutex<Option<NetworkAddr>>>,
}
impl SharedNetworkAddr {
    pub fn ip(&self) -> Option<Ipv4Addr> {
        self.inner.lock().map(|v| v.ip)
    }
    pub fn get(&self) -> Option<NetworkAddr> {
        *self.inner.lock()
    }
    pub fn set(&self, addr: NetworkAddr) {
        *self.inner.lock() = Some(addr);
    }
    pub fn clear(&self) {
        *self.inner.lock() = None;
    }

    /// Reconcile an opaque connection ID. VPN prefix and gateway fields are unused.
    pub fn reconcile_server(&self, ip: Ipv4Addr, prefix_len: u8, gateway: Ipv4Addr) -> bool {
        let _ = (prefix_len, gateway);
        crate::connection_id::ConnectionId::from_encoded(u32::from(ip)).is_ok()
            && self
                .inner
                .lock()
                .as_ref()
                .is_some_and(|current| current.ip == ip)
    }
}

/// 应用网络地址上下文。
#[derive(Clone)]
pub(crate) struct NetworkRoute {
    pub network: SharedNetworkAddr,
}

impl NetworkRoute {
    pub fn new(network: SharedNetworkAddr) -> Self {
        Self { network }
    }

    /// 检查 IP 是否属于当前应用网络。
    pub fn network_contains(&self, ip: &Ipv4Addr) -> bool {
        self.network.get().is_some()
            && crate::connection_id::ConnectionId::from_encoded(u32::from(*ip)).is_ok()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PeerClientInfo {
    pub nat_info: Option<NatInfo>,
}

#[derive(Clone, Default)]
pub(crate) struct PeerInfoMap {
    inner: Arc<Mutex<HashMap<Ipv4Addr, PeerClientInfo>>>,
}

impl PeerInfoMap {
    pub fn get(&self, ip: &Ipv4Addr) -> Option<PeerClientInfo> {
        self.inner.lock().get(ip).cloned()
    }

    /// 更新对端 NAT 信息；返回 true 表示发生了“身份级”变化
    /// （网络切换/NAT 重启等，对称 NAT 的端口抖动不算）。
    pub fn update_nat_info(&self, ip: Ipv4Addr, nat_info: NatInfo) -> bool {
        let mut guard = self.inner.lock();
        if let Some(v) = guard.get_mut(&ip) {
            let changed = v
                .nat_info
                .as_ref()
                .is_some_and(|old| nat::nat_identity_changed(old, &nat_info));
            v.nat_info = Some(nat_info);
            return changed;
        }
        guard.insert(
            ip,
            PeerClientInfo {
                nat_info: Some(nat_info),
            },
        );
        false
    }

    pub fn clear(&self) {
        self.inner.lock().clear();
    }
}

#[derive(Clone, Default)]
pub(crate) struct ServerInfoCollection {
    client_simple_list: Arc<RwLock<Vec<ClientSimpleInfo>>>,
    server_node_map: Arc<RwLock<HashMap<u32, ServerNodeInfo>>>,
}
#[derive(Clone, Default)]
pub struct ServerNodeInfo {
    pub server_id: u32,
    pub server_addr: ProtocolAddress,
    pub connected: bool,
    pub rtt: Option<u32>,
    pub data_version: u64,
    pub client_map: HashMap<Ipv4Addr, ClientSimpleInfo>,
    pub last_connected_time: Option<i64>,
    pub disconnected_time: Option<i64>,
    pub server_version: Option<String>,
    pub server_instance_id: Vec<u8>,
    pub multi_link_supported: bool,
}
impl ServerInfoCollection {
    pub fn server_node_list(&self) -> Vec<ServerNodeInfo> {
        self.server_node_map.read().values().cloned().collect()
    }
    pub fn update_server(&self, addr: Vec<(u32, ProtocolAddress)>) {
        let mut server_node_map_guard = self.server_node_map.write();
        let mut client_simple_list_guard = self.client_simple_list.write();
        server_node_map_guard.clear();
        client_simple_list_guard.clear();
        for (server_id, server_addr) in addr {
            let server_node = ServerNodeInfo {
                server_id,
                server_addr,
                ..Default::default()
            };
            server_node_map_guard.insert(server_id, server_node);
        }
    }

    pub fn find_ip_to_server(&self, server_ids: &[u32], ip: &Ipv4Addr) -> Option<u32> {
        self.servers_for_ip_by_latency(server_ids, ip)
            .into_iter()
            .next()
    }
    pub fn servers_for_ip_by_latency(&self, server_ids: &[u32], ip: &Ipv4Addr) -> Vec<u32> {
        let map = self.server_node_map.read();
        let mut servers = server_ids
            .iter()
            .filter_map(|id| {
                let server = map.get(id)?;

                if !server.connected {
                    return None;
                }

                let client = server.client_map.get(ip)?;
                if !client.online {
                    return None;
                }

                let rtt = server.rtt.unwrap_or(u32::MAX);

                Some((*id, rtt))
            })
            .collect::<Vec<_>>();
        servers.sort_unstable_by_key(|(id, rtt)| (*rtt, *id));
        servers.into_iter().map(|(id, _)| id).collect()
    }
    pub fn client_online_ips(&self) -> Vec<Ipv4Addr> {
        self.client_simple_list
            .read()
            .iter()
            .filter(|v| {
                v.online && matches!(v.client_type, ClientType::Vnt | ClientType::RemoteDesktop)
            })
            .map(|c| c.ip)
            .collect()
    }
    pub fn client_ips(&self) -> Vec<ClientSimpleInfo> {
        self.client_simple_list.read().clone()
    }
    #[cfg(test)]
    pub(crate) fn client_type(&self, ip: &Ipv4Addr) -> Option<ClientType> {
        self.client_simple_list
            .read()
            .iter()
            .find(|client| client.ip == *ip && client.online)
            .map(|client| client.client_type)
    }
    pub fn data_version(&self, server_id: u32) -> u64 {
        self.server_node_map
            .read()
            .get(&server_id)
            .map(|v| v.data_version)
            .unwrap_or(0)
    }

    pub fn update_client_simple_list(
        &self,
        server_id: u32,
        self_ip: Ipv4Addr,
        client_simple_list: ClientSimpleInfoList,
        now: i64,
    ) -> Vec<Ipv4Addr> {
        let mut guard = self.server_node_map.write();
        let server_node = guard.entry(server_id).or_default();
        if now > client_simple_list.time {
            server_node.rtt = Some((now - client_simple_list.time) as u32);
        }
        server_node.data_version = client_simple_list.data_version;
        let map: HashMap<Ipv4Addr, ClientSimpleInfo> = client_simple_list
            .list
            .into_iter()
            .filter(|v| v.ip != self_ip)
            .map(|info| (info.ip, info))
            .collect();

        if client_simple_list.is_all {
            server_node.client_map = map;
        } else {
            server_node.client_map.extend(map);
        }
        let client_simple_map = merged_client_simple_map(&guard);

        let mut guard = self.client_simple_list.write();
        let previous_online: HashMap<Ipv4Addr, bool> =
            guard.iter().map(|info| (info.ip, info.online)).collect();
        let mut changed = Vec::new();
        for (ip, info) in &client_simple_map {
            if previous_online.get(ip).copied().unwrap_or(false) != info.online {
                changed.push(*ip);
            }
        }
        for (ip, was_online) in previous_online {
            if was_online && !client_simple_map.contains_key(&ip) {
                changed.push(ip);
            }
        }
        *guard = client_simple_map.into_values().collect();
        changed
    }
    pub fn set_server_connected(&self, server_id: u32, val: bool) -> bool {
        let mut mutex_guard = self.server_node_map.write();
        let server_node = mutex_guard.entry(server_id).or_default();
        let old = server_node.connected;
        server_node.connected = val;
        if !val {
            // Keep historical entries for device lists, but never reactivate
            // them merely because the transport reconnects. Version zero asks
            // the server for a fresh snapshot after registration.
            server_node.data_version = 0;
            for client in server_node.client_map.values_mut() {
                client.online = false;
            }
        }
        let clients = merged_client_simple_map(&mutex_guard)
            .into_values()
            .collect();
        *self.client_simple_list.write() = clients;
        old
    }
    pub fn is_any_server_connected(&self, server_ids: Option<&[u32]>) -> bool {
        let guard = self.server_node_map.read();
        if let Some(server_ids) = server_ids {
            for id in server_ids {
                if guard.get(id).map(|v| v.connected).unwrap_or(false) {
                    return true;
                }
            }
        } else {
            for server_node in guard.values() {
                if server_node.connected {
                    return true;
                }
            }
        }

        false
    }
    pub fn is_server_connected(&self, server_id: u32) -> bool {
        self.server_node_map
            .read()
            .get(&server_id)
            .map(|v| v.connected)
            .unwrap_or(false)
    }
    pub fn set_last_connected_time(&self, server_id: u32, last_connected_time: Option<i64>) {
        self.server_node_map
            .write()
            .entry(server_id)
            .or_default()
            .last_connected_time = last_connected_time;
    }
    pub fn set_disconnected_time(&self, server_id: u32, last_connected_time: Option<i64>) {
        self.server_node_map
            .write()
            .entry(server_id)
            .or_default()
            .disconnected_time = last_connected_time;
    }
    pub fn set_server_rtt(&self, server_id: u32, rtt: u32) {
        if let Some(v) = self.server_node_map.write().get_mut(&server_id) {
            v.rtt = Some(rtt);
        }
    }
    pub fn set_server_version(&self, server_id: u32, version: String) {
        if let Some(v) = self.server_node_map.write().get_mut(&server_id) {
            v.server_version = Some(version);
        }
    }
    pub fn set_server_identity(&self, server_id: u32, instance_id: Vec<u8>, supported: bool) {
        if let Some(v) = self.server_node_map.write().get_mut(&server_id) {
            v.server_instance_id = instance_id;
            v.multi_link_supported = supported;
        }
    }
    pub fn server_instance_id(&self, server_id: u32) -> Option<Vec<u8>> {
        self.server_node_map
            .read()
            .get(&server_id)
            .filter(|server| server.multi_link_supported && !server.server_instance_id.is_empty())
            .map(|server| server.server_instance_id.clone())
    }
    pub fn get_server_rtt(&self, ip: &Ipv4Addr) -> Option<u32> {
        let server_node_map_guard = self.server_node_map.read();
        for server_node in server_node_map_guard.values() {
            if !server_node.connected {
                continue;
            }
            if let Some(v) = server_node.client_map.get(ip)
                && v.online
            {
                return server_node.rtt;
            }
        }
        None
    }
    #[cfg(test)]
    fn exists_online_client_ip(&self, ip: &Ipv4Addr) -> bool {
        self.client_simple_list
            .read()
            .iter()
            .any(|v| v.ip == *ip && v.online)
    }
    pub fn clear(&self) {
        self.client_simple_list.write().clear();
        let mut guard = self.server_node_map.write();
        for server_node in guard.values_mut() {
            server_node.connected = false;
            server_node.rtt = None;
            server_node.data_version = 0;
            server_node.client_map.clear();
            server_node.last_connected_time = None;
            server_node.disconnected_time = None;
            server_node.server_instance_id.clear();
            server_node.multi_link_supported = false;
        }
    }
}

/// Merge server snapshots without treating a disconnected server's cached
/// state as current reachability. The cached maps themselves are retained so
/// reconnecting servers can continue incremental synchronization.
fn merged_client_simple_map(
    servers: &HashMap<u32, ServerNodeInfo>,
) -> HashMap<Ipv4Addr, ClientSimpleInfo> {
    let mut clients = HashMap::<Ipv4Addr, ClientSimpleInfo>::new();
    // Connected snapshots are authoritative. Prefer an online snapshot's
    // metadata when connected servers temporarily disagree about one IP.
    for server in servers.values().filter(|server| server.connected) {
        for snapshot in server.client_map.values() {
            if let Some(client) = clients.get_mut(&snapshot.ip) {
                let was_online = client.online;
                let prefer_snapshot = (snapshot.online && !was_online)
                    || (snapshot.online == was_online
                        && snapshot.client_type as i32 > client.client_type as i32);
                if prefer_snapshot {
                    *client = snapshot.clone();
                }
                client.online = was_online || snapshot.online;
            } else {
                clients.insert(snapshot.ip, snapshot.clone());
            }
        }
    }
    // Retain disconnected snapshots only as offline history. They must never
    // overwrite metadata supplied by a currently connected server.
    for server in servers.values().filter(|server| !server.connected) {
        for snapshot in server.client_map.values() {
            clients.entry(snapshot.ip).or_insert_with(|| {
                let mut client = snapshot.clone();
                client.online = false;
                client
            });
        }
    }
    clients
}

#[cfg(test)]
mod server_identity_tests {
    use super::ServerInfoCollection;
    use crate::tunnel_core::server::transport::config::ProtocolAddress;

    #[test]
    fn grouping_requires_both_instance_id_and_multi_link_capability() {
        let servers = ServerInfoCollection::default();
        servers.update_server(vec![(0, ProtocolAddress::default())]);

        servers.set_server_identity(0, vec![7; 32], false);
        assert_eq!(servers.server_instance_id(0), None);

        servers.set_server_identity(0, vec![7; 32], true);
        assert_eq!(servers.server_instance_id(0), Some(vec![7; 32]));

        servers.clear();
        assert_eq!(servers.server_instance_id(0), None);
    }
}

#[cfg(test)]
mod client_status_tests {
    use super::ServerInfoCollection;
    use crate::protocol::control_message::{ClientSimpleInfo, ClientSimpleInfoList, ClientType};
    use crate::tunnel_core::server::transport::config::ProtocolAddress;
    use std::net::Ipv4Addr;

    fn update(servers: &ServerInfoCollection, peer: Ipv4Addr, online: bool) -> Vec<Ipv4Addr> {
        servers.update_client_simple_list(
            0,
            Ipv4Addr::new(10, 26, 0, 1),
            ClientSimpleInfoList {
                data_version: 1,
                list: vec![ClientSimpleInfo {
                    ip: peer,
                    online,
                    client_type: ClientType::Vnt,
                }],
                is_all: true,
                time: 0,
            },
            0,
        )
    }

    #[test]
    fn online_transitions_are_reported_once() {
        let servers = ServerInfoCollection::default();
        servers.update_server(vec![(0, ProtocolAddress::default())]);
        servers.set_server_connected(0, true);
        let peer = Ipv4Addr::new(10, 26, 0, 2);

        assert_eq!(update(&servers, peer, true), vec![peer]);
        assert!(update(&servers, peer, true).is_empty());
        assert_eq!(update(&servers, peer, false), vec![peer]);
        assert!(update(&servers, peer, false).is_empty());
        assert_eq!(update(&servers, peer, true), vec![peer]);
    }

    #[test]
    fn disappearing_from_full_snapshot_is_one_offline_transition() {
        let servers = ServerInfoCollection::default();
        servers.update_server(vec![(0, ProtocolAddress::default())]);
        servers.set_server_connected(0, true);
        let peer = Ipv4Addr::new(10, 26, 0, 2);
        assert_eq!(update(&servers, peer, true), vec![peer]);

        let empty_snapshot = || ClientSimpleInfoList {
            data_version: 2,
            list: Vec::new(),
            is_all: true,
            time: 0,
        };
        assert_eq!(
            servers.update_client_simple_list(0, Ipv4Addr::new(10, 26, 0, 1), empty_snapshot(), 0,),
            vec![peer]
        );
        assert!(
            servers
                .update_client_simple_list(0, Ipv4Addr::new(10, 26, 0, 1), empty_snapshot(), 0,)
                .is_empty()
        );
    }

    #[test]
    fn relay_clients_keep_their_type_and_are_excluded_from_p2p_targets() {
        let servers = ServerInfoCollection::default();
        servers.update_server(vec![
            (0, ProtocolAddress::default()),
            (1, ProtocolAddress::default()),
        ]);
        let self_ip = Ipv4Addr::new(10, 26, 0, 1);
        let ikev2 = Ipv4Addr::new(10, 26, 0, 2);
        let wireguard = Ipv4Addr::new(10, 26, 0, 3);
        servers.set_server_connected(0, true);
        servers.set_server_connected(1, true);
        for (server_id, ip, client_type) in [
            (0, ikev2, ClientType::Ikev2),
            (1, wireguard, ClientType::Wireguard),
        ] {
            servers.update_client_simple_list(
                server_id,
                self_ip,
                ClientSimpleInfoList {
                    data_version: 1,
                    list: vec![ClientSimpleInfo {
                        ip,
                        online: true,
                        client_type,
                    }],
                    is_all: true,
                    time: 0,
                },
                0,
            );
        }

        assert_eq!(servers.client_type(&ikev2), Some(ClientType::Ikev2));
        assert_eq!(servers.client_type(&wireguard), Some(ClientType::Wireguard));
        assert!(!servers.client_online_ips().contains(&ikev2));
        assert!(!servers.client_online_ips().contains(&wireguard));
    }

    #[test]
    fn disconnected_server_snapshot_is_retained_but_not_reachable() {
        let servers = ServerInfoCollection::default();
        servers.update_server(vec![(0, ProtocolAddress::default())]);
        let peer = Ipv4Addr::new(10, 26, 0, 2);

        servers.set_server_connected(0, true);
        assert_eq!(update(&servers, peer, true), vec![peer]);
        assert!(servers.exists_online_client_ip(&peer));
        assert!(servers.is_server_connected(0));

        servers.set_server_connected(0, false);
        assert!(!servers.exists_online_client_ip(&peer));
        assert!(!servers.is_server_connected(0));
        let cached = servers
            .client_ips()
            .into_iter()
            .find(|client| client.ip == peer)
            .expect("disconnected snapshots remain available as offline history");
        assert!(!cached.online);

        servers.set_server_connected(0, true);
        assert!(!servers.exists_online_client_ip(&peer));
        assert_eq!(update(&servers, peer, true), vec![peer]);
        assert!(servers.exists_online_client_ip(&peer));
    }

    #[test]
    fn disconnected_server_metadata_does_not_override_connected_snapshot() {
        let servers = ServerInfoCollection::default();
        servers.update_server(vec![
            (0, ProtocolAddress::default()),
            (1, ProtocolAddress::default()),
        ]);
        let peer = Ipv4Addr::new(10, 26, 0, 2);

        servers.set_server_connected(0, true);
        servers.set_server_connected(1, true);
        servers.update_client_simple_list(
            0,
            Ipv4Addr::new(10, 26, 0, 1),
            ClientSimpleInfoList {
                data_version: 1,
                list: vec![ClientSimpleInfo {
                    ip: peer,
                    client_type: ClientType::Vnt,
                    online: true,
                }],
                is_all: true,
                time: 0,
            },
            0,
        );
        servers.update_client_simple_list(
            1,
            Ipv4Addr::new(10, 26, 0, 1),
            ClientSimpleInfoList {
                data_version: 1,
                list: vec![ClientSimpleInfo {
                    ip: peer,
                    client_type: ClientType::Wireguard,
                    online: true,
                }],
                is_all: true,
                time: 0,
            },
            0,
        );

        servers.set_server_connected(1, false);

        let client = servers
            .client_ips()
            .into_iter()
            .find(|client| client.ip == peer)
            .unwrap();
        assert!(client.online);
        assert_eq!(client.client_type, ClientType::Vnt);
    }
}
#[derive(Copy, Clone, Debug)]
pub struct NetworkAddr {
    pub gateway: Option<Ipv4Addr>,
    pub broadcast: Ipv4Addr,
    pub ip: Ipv4Addr,
    pub prefix_len: u8,
}
impl NetworkAddr {
    pub fn network(&self) -> Ipv4Net {
        Ipv4Net::new_assert(self.ip, self.prefix_len)
    }
}

impl AppState {
    pub fn stop_network(&self) {
        self.managed_config_closed.store(true, Ordering::Release);
        self.managed_config_notify.notify_waiters();
        self.network.clear();
        self.server_info_collection.clear();
        self.peer_map.clear();
        self.route_table.clear();
        self.node_info_map.clear();
        self.nat_info.clear();
        self.punch_backoff.clear();
        self.packet_loss_stats.clear();
        self.traffic_stats.clear();
        self.p2p_listen_addrs.lock().clear();
    }

    pub fn get_network(&self) -> Option<NetworkAddr> {
        self.network.get()
    }
    pub fn client_ips(&self) -> Vec<ClientSimpleInfo> {
        self.server_info_collection.client_ips()
    }
    pub fn get_peer_info(&self, ip: &Ipv4Addr) -> Option<PeerClientInfo> {
        self.peer_map.get(ip)
    }

    pub fn set_config(&self, config: Box<Config>) {
        *self.config.lock() = Some(config);
    }

    pub fn get_config(&self) -> Option<Box<Config>> {
        self.config.lock().clone()
    }
    pub(crate) fn set_p2p_listen_addrs(&self, addrs: Vec<TunnelListenAddr>) {
        *self.p2p_listen_addrs.lock() = addrs;
    }
    pub fn p2p_listen_addrs(&self) -> Vec<TunnelListenAddr> {
        self.p2p_listen_addrs.lock().clone()
    }
    pub(crate) fn push_subscription_config(&self, config: SubscriptionConfigEnvelope) {
        let mut hasher = Sha256::new();
        hasher.update(config.toml.as_bytes());
        hasher.update(config.managed_ip.octets());
        hasher.update([config.managed_prefix_len]);
        hasher.update(config.managed_device_name.as_bytes());
        let actual_hash = hasher.finalize();
        if config.content_sha256.as_slice() != actual_hash.as_slice() {
            log::error!(
                "拒绝来自 {} 的订阅配置 revision {}：内容哈希不匹配",
                config.source_server_id,
                config.revision
            );
            return;
        }
        {
            let mut hashes = self.managed_config_hashes.lock();
            if let Some(existing) = hashes.get(&config.revision)
                && existing != &config.content_sha256
            {
                log::error!(
                    "订阅配置协议错误：revision {} 出现不同内容哈希（来源 {}）",
                    config.revision,
                    config.source_server_id
                );
                return;
            }
            hashes.insert(config.revision, config.content_sha256.clone());
            if hashes.len() > 32
                && let Some(oldest) = hashes.keys().copied().min()
            {
                hashes.remove(&oldest);
            }
        }
        let mut queue = self.managed_config_updates.lock();
        // Re-delivery of an identical revision is required after a reconnect
        // when the host reported an ERROR and has not advanced its locally
        // applied revision.  Only coalesce a copy that is still pending.
        if queue
            .iter()
            .any(|pending| pending.revision == config.revision)
        {
            return;
        }
        if queue.len() >= 8 {
            queue.pop_front();
        }
        queue.push_back(config);
        drop(queue);
        self.managed_config_notify.notify_one();
    }
    pub fn take_subscription_config_updates(&self) -> Vec<SubscriptionConfigEnvelope> {
        self.managed_config_updates.lock().drain(..).collect()
    }
    pub async fn next_subscription_config_updates(
        &self,
    ) -> Option<Vec<SubscriptionConfigEnvelope>> {
        loop {
            let notified = self.managed_config_notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            let updates = self.take_subscription_config_updates();
            if !updates.is_empty() {
                return Some(updates);
            }
            if self.managed_config_closed.load(Ordering::Acquire) {
                return None;
            }
            notified.await;
        }
    }
}

#[cfg(test)]
mod optional_gateway_tests {
    use super::{AppState, NetworkAddr, SharedNetworkAddr};
    use crate::protocol::control_message::{SubscriptionConfigEnvelope, SubscriptionServerProof};
    use sha2::{Digest, Sha256};
    use std::net::Ipv4Addr;

    fn config(revision: u64, toml: &str) -> SubscriptionConfigEnvelope {
        let managed_ip = Ipv4Addr::new(10, 26, 0, 2);
        let managed_prefix_len = 24;
        let managed_device_name = "android".to_string();
        let mut hasher = Sha256::new();
        hasher.update(toml.as_bytes());
        hasher.update(managed_ip.octets());
        hasher.update([managed_prefix_len]);
        hasher.update(managed_device_name.as_bytes());
        SubscriptionConfigEnvelope {
            connection_id: Some(1001),
            revision,
            toml: toml.to_string(),
            managed_ip,
            managed_prefix_len,
            managed_device_name,
            server_proof: SubscriptionServerProof {
                server_nonce: vec![],
                server_proof: vec![],
                target_revision: revision,
            },
            network_code: "network".to_string(),
            device_id: "device".to_string(),
            source_server_id: "server".to_string(),
            content_sha256: hasher.finalize().to_vec(),
        }
    }

    #[test]
    fn servers_reconcile_only_the_connection_id() {
        let shared = SharedNetworkAddr::default();
        let key = "001"
            .parse::<crate::connection_id::ConnectionId>()
            .unwrap()
            .transport_key();
        shared.set(NetworkAddr {
            gateway: None,
            broadcast: Ipv4Addr::UNSPECIFIED,
            ip: key,
            prefix_len: 0,
        });
        assert!(shared.reconcile_server(key, 0, Ipv4Addr::UNSPECIFIED));
        assert!(shared.reconcile_server(key, 24, Ipv4Addr::LOCALHOST));
        assert!(
            !shared.reconcile_server(
                "0001"
                    .parse::<crate::connection_id::ConnectionId>()
                    .unwrap()
                    .transport_key(),
                0,
                Ipv4Addr::UNSPECIFIED
            )
        );
        assert_eq!(shared.get().unwrap().gateway, None);
    }

    #[test]
    fn identical_unapplied_revision_can_be_redelivered_after_drain() {
        let state = AppState::default();
        let update = config(7, "server = []");
        state.push_subscription_config(update.clone());
        assert_eq!(state.take_subscription_config_updates().len(), 1);

        state.push_subscription_config(update);
        assert_eq!(state.take_subscription_config_updates().len(), 1);
    }

    #[test]
    fn identical_pending_revision_is_coalesced() {
        let state = AppState::default();
        let update = config(7, "server = []");
        state.push_subscription_config(update.clone());
        state.push_subscription_config(update);
        assert_eq!(state.take_subscription_config_updates().len(), 1);
    }
}
impl AppState {
    pub fn get_punch_info(&self, target: Ipv4Addr) -> Option<PunchInfo> {
        let punch_model = self
            .config
            .lock()
            .as_ref()
            .map(|config| punch_model_for(&config.punch_model, &target))
            .unwrap_or_else(rustp2p_core::punch::PunchPolicySet::all);
        self.nat_info.get().map(|info| PunchInfo {
            nat_info: self.filter_ip(info),
            punch_model,
        })
    }
    pub fn get_nat_info(&self) -> Option<NatInfo> {
        self.nat_info.get().map(|info| self.filter_ip(info))
    }
    pub fn filter_ip(&self, info: NatInfo) -> NatInfo {
        info
    }
}
