use crate::context::config::{PunchRule, allow_punch, punch_model_for};
use crate::context::nat::PunchBackoff;
use crate::context::{ServerInfoCollection, SharedNetworkAddr};
use crate::crypto::PacketCrypto;
use crate::protocol::client_message::{
    NETWORK_CODE_HASH_LEN, NodeIdentityTemplate, PunchInfo, network_code_hash,
};
use crate::protocol::ip_packet_protocol::{HEAD_LENGTH, MsgType, NetPacket};
use crate::protocol::transmission::TransmissionBytes;
use crate::runtime_config::RuntimePolicyStore;
use crate::tunnel_core::outbound::BasicOutbound;
use crate::tunnel_core::p2p::node_info::NodeInfoMap;
use crate::tunnel_core::p2p::route_table::RouteTable;
use crate::tunnel_core::server::outbound::ServerOutbound;
use crate::utils::task_control::TaskGroup;
use anyhow::bail;
use futures::future::BoxFuture;
use log::error;
use parking_lot::Mutex;
use rand::seq::SliceRandom;
use rustp2p_core::punch::{PunchModel, PunchPolicy, PunchPolicySet, Puncher};
use std::net::Ipv4Addr;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

const MAX_CONCURRENT_PUNCHES: usize = 1;
const MAX_PUNCH_DURATION: Duration = Duration::from_secs(10);
const PROBE_REPLY_WINDOW: Duration = Duration::from_secs(20);
const PROBE_READINESS_CHECK: Duration = Duration::from_secs(2);
const PUNCH_POLICIES: [PunchPolicy; 4] = [
    PunchPolicy::IPv4Tcp,
    PunchPolicy::IPv4Udp,
    PunchPolicy::IPv6Tcp,
    PunchPolicy::IPv6Udp,
];

pub struct ProbeDecision {
    pub allowed: bool,
    pub retry_after: Duration,
}

type ReserveProbe = dyn Fn() -> BoxFuture<'static, ProbeDecision> + Send + Sync;

#[derive(Clone)]
pub struct ProbeControl(Arc<ProbeState>);

struct ProbeState {
    peer: Ipv4Addr,
    reserve: Option<Box<ReserveProbe>>,
    active: Mutex<Option<CancellationToken>>,
    reply_until: Mutex<Option<Instant>>,
}

impl std::fmt::Debug for ProbeControl {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ProbeControl")
    }
}

impl ProbeControl {
    fn new(peer: Ipv4Addr, reserve: Option<Box<ReserveProbe>>) -> Self {
        Self(Arc::new(ProbeState {
            peer,
            reserve,
            active: Mutex::new(None),
            reply_until: Mutex::new(None),
        }))
    }

    pub fn initiate(
        peer: Ipv4Addr,
        reserve: impl Fn() -> BoxFuture<'static, ProbeDecision> + Send + Sync + 'static,
    ) -> Self {
        Self::new(peer, Some(Box::new(reserve)))
    }

    pub fn respond(peer: Ipv4Addr) -> Self {
        Self::new(peer, None)
    }

    pub fn enable(&self, active: CancellationToken) {
        if self.0.reserve.is_some() {
            *self.0.reply_until.lock() = None;
            *self.0.active.lock() = Some(active);
        }
    }

    fn active(&self) -> Option<CancellationToken> {
        self.0
            .active
            .lock()
            .clone()
            .filter(|token| !token.is_cancelled())
    }

    fn arm_reply(&self) {
        *self.0.reply_until.lock() = Some(Instant::now() + PROBE_REPLY_WINDOW);
    }

    fn accept_reply(&self, peer: Ipv4Addr) -> bool {
        peer == self.0.peer
            && self.active().is_some()
            && self
                .0
                .reply_until
                .lock()
                .take()
                .is_some_and(|until| until > Instant::now())
    }

    fn accept_request(&self, peer: Ipv4Addr) -> bool {
        self.0.reserve.is_none() && peer == self.0.peer
    }
}

#[derive(Clone)]
struct PunchLimiter {
    semaphore: Arc<Semaphore>,
}

impl Default for PunchLimiter {
    fn default() -> Self {
        Self {
            semaphore: Arc::new(Semaphore::new(MAX_CONCURRENT_PUNCHES)),
        }
    }
}

impl PunchLimiter {
    fn try_acquire(&self) -> Option<OwnedSemaphorePermit> {
        self.semaphore.clone().try_acquire_owned().ok()
    }
}

pub struct PunchTaskContext {
    pub network: SharedNetworkAddr,
    pub server_info: ServerInfoCollection,
    pub punch_backoff: PunchBackoff,
    pub punch_info_getter: PunchInfoGetter,
    pub policy: RuntimePolicyStore,
    pub node_info_map: NodeInfoMap,
    pub probe_control: Option<ProbeControl>,
}

pub type PunchInfoGetter = std::sync::Arc<dyn Fn(Ipv4Addr) -> Option<PunchInfo> + Send + Sync>;

fn is_other_peer(src_ip: Ipv4Addr, dest_ip: Ipv4Addr) -> bool {
    dest_ip != src_ip
}

pub async fn punch_task(
    tunnel_to_server: ServerOutbound,
    route_table: RouteTable,
    ctx: PunchTaskContext,
) -> anyhow::Result<()> {
    if let Some(control) = &ctx.probe_control {
        return scheduled_punch_task(&tunnel_to_server, &route_table, &ctx, control).await;
    }
    loop {
        tokio::time::sleep(Duration::from_secs(5)).await;
        let Some(src_ip) = ctx.network.ip() else {
            continue;
        };
        if ctx.policy.load().no_punch || !ctx.server_info.is_any_server_connected(None) {
            continue;
        }
        let mut list = ctx.server_info.client_online_ips();
        list.retain(|dest_ip| {
            is_other_peer(src_ip, *dest_ip)
                && route_table.p2p_num(dest_ip) == 0
                && allow_punch(&ctx.policy.load().turn, dest_ip)
                && ctx.punch_backoff.should_punch(*dest_ip)
        });
        let mut list = list
            .into_iter()
            .filter_map(|dest_ip| {
                let mut punch_info = (ctx.punch_info_getter)(dest_ip)?;
                let missing = route_table.missing_punch_policies(&dest_ip, &punch_info.punch_model);
                if !has_any_punch_policy(&missing) {
                    return None;
                }
                punch_info.punch_model = missing;
                Some((dest_ip, punch_info))
            })
            .collect::<Vec<_>>();
        list.shuffle(&mut rand::rng());
        list.truncate(5);
        for (dest_ip, punch_info) in list {
            // should_punch() 只用于候选过滤；最终必须原子占用，
            // 防止并发调度或重复报文同时启动同一目标。
            if !ctx.punch_backoff.try_begin(dest_ip) {
                continue;
            }
            log::info!("punching {dest_ip}");

            if let Err(e) = request_punch(&tunnel_to_server, src_ip, dest_ip, punch_info).await {
                error!("punch send error {:?}", e);
            }
        }
    }
}

async fn request_punch(
    server: &ServerOutbound,
    src: Ipv4Addr,
    peer: Ipv4Addr,
    info: PunchInfo,
) -> anyhow::Result<()> {
    let data = info.encode();
    let mut frame = NetPacket::new(TransmissionBytes::zeroed_size(
        HEAD_LENGTH + data.len(),
        server.encrypt_reserve(),
    ))?;
    frame.set_msg_type(MsgType::PunchStart1);
    frame.set_ttl(2);
    frame.set_src_id(src.into());
    frame.set_dest_id(peer.into());
    frame.set_payload(data.as_ref())?;
    server.send(peer, frame).await
}

async fn scheduled_punch_task(
    server: &ServerOutbound,
    routes: &RouteTable,
    ctx: &PunchTaskContext,
    control: &ProbeControl,
) -> anyhow::Result<()> {
    let Some(reserve) = &control.0.reserve else {
        return Ok(());
    };
    let peer = control.0.peer;
    let ready = || {
        let policy = ctx.policy.load();
        !policy.no_punch
            && routes.p2p_num(&peer) == 0
            && allow_punch(&policy.turn, &peer)
            && ctx.server_info.is_any_server_connected(None)
            && ctx.server_info.client_online_ips().contains(&peer)
    };
    let mut next = Instant::now();
    loop {
        tokio::time::sleep_until(next).await;
        next = Instant::now() + PROBE_READINESS_CHECK;
        let (Some(active), Some(src)) = (control.active(), ctx.network.ip()) else {
            continue;
        };
        if !ready() {
            continue;
        }
        let Some(info) = (ctx.punch_info_getter)(peer) else {
            continue;
        };
        if !has_any_punch_policy(&info.punch_model) {
            continue;
        }
        let decision = tokio::select! {
            biased;
            _ = active.cancelled() => continue,
            decision = reserve() => decision,
        };
        next = Instant::now()
            + decision
                .retry_after
                .clamp(Duration::from_secs(1), Duration::from_secs(3600));
        if decision.allowed && !active.is_cancelled() && ready() {
            control.arm_reply();
            if let Err(error) = request_punch(server, src, peer, info).await {
                log::debug!("scheduled punch unavailable: {error}");
            }
        }
    }
}

#[derive(Clone)]
pub struct NatPuncher {
    network: SharedNetworkAddr,
    punch_backoff: PunchBackoff,
    puncher: Option<Puncher>,
    packet_crypto: PacketCrypto,
    limiter: PunchLimiter,
    policy: RuntimePolicyStore,
    network_code_hash: [u8; NETWORK_CODE_HASH_LEN],
    route_table: RouteTable,
    tasks: TaskGroup,
    probe_control: Option<ProbeControl>,
}

impl NatPuncher {
    pub fn new(
        network: SharedNetworkAddr,
        punch_backoff: PunchBackoff,
        puncher: Option<Puncher>,
        packet_crypto: PacketCrypto,
        policy: RuntimePolicyStore,
        identity: NodeIdentityTemplate,
        route_table: RouteTable,
        tasks: TaskGroup,
        probe_control: Option<ProbeControl>,
    ) -> Self {
        Self {
            network,
            punch_backoff,
            puncher,
            packet_crypto,
            limiter: PunchLimiter::default(),
            policy,
            network_code_hash: network_code_hash(&identity.network_code),
            route_table,
            tasks,
            probe_control,
        }
    }
    pub(crate) fn server_coordinated(&self) -> bool {
        self.probe_control.is_some()
    }
    pub fn punch(
        &self,
        dest_ip: Ipv4Addr,
        punch_info: PunchInfo,
    ) -> anyhow::Result<Option<PunchPolicySet>> {
        let Some(puncher) = self.puncher.clone() else {
            return Ok(None);
        };
        if self.policy.load().no_punch || self.route_table.p2p_num(&dest_ip) != 0 {
            return Ok(None);
        }
        let Some((punch_model, effective_policies)) =
            self.effective_punch_model(dest_ip, &punch_info)
        else {
            log::debug!("skip punch to {dest_ip}: punch model intersection is empty");
            return Ok(None);
        };
        let Some(permit) = self.limiter.try_acquire() else {
            log::debug!("skip punch to {dest_ip}: concurrent punch limit reached");
            return Ok(None);
        };
        if !self.probe_control.as_ref().map_or_else(
            || self.punch_backoff.try_begin_punch(dest_ip),
            |probe| probe.accept_request(dest_ip),
        ) {
            log::debug!("skip punch to {dest_ip}: no current probe or cooldown active");
            return Ok(None);
        }
        self.spawn_punch(
            puncher,
            dest_ip,
            punch_info,
            punch_model,
            Some(Duration::from_millis(50)),
            permit,
        )?;
        Ok(Some(effective_policies))
    }
    pub fn punch_uncheck(&self, dest_ip: Ipv4Addr, punch_info: PunchInfo) -> anyhow::Result<()> {
        self.punch_uncheck_delay(dest_ip, punch_info, None)
    }
    fn punch_uncheck_delay(
        &self,
        dest_ip: Ipv4Addr,
        punch_info: PunchInfo,
        time: Option<Duration>,
    ) -> anyhow::Result<()> {
        let Some(puncher) = self.puncher.clone() else {
            return Ok(());
        };
        if self.policy.load().no_punch || self.route_table.p2p_num(&dest_ip) != 0 {
            return Ok(());
        }
        let Some((punch_model, _)) = self.effective_punch_model(dest_ip, &punch_info) else {
            log::debug!("skip punch to {dest_ip}: punch model intersection is empty");
            return Ok(());
        };
        let Some(permit) = self.limiter.try_acquire() else {
            log::debug!("skip punch to {dest_ip}: concurrent punch limit reached");
            return Ok(());
        };
        if !self.probe_control.as_ref().map_or_else(
            || self.punch_backoff.try_begin_punch(dest_ip),
            |probe| probe.accept_reply(dest_ip),
        ) {
            log::debug!("skip punch to {dest_ip}: no current probe or cooldown active");
            return Ok(());
        }
        self.spawn_punch(puncher, dest_ip, punch_info, punch_model, time, permit)
    }
    fn effective_punch_model(
        &self,
        dest_ip: Ipv4Addr,
        punch_info: &PunchInfo,
    ) -> Option<(PunchModel, PunchPolicySet)> {
        let policy = self.policy.load();
        effective_punch_model(&policy.punch_model, dest_ip, punch_info.punch_model.clone())
    }
    fn spawn_punch(
        &self,
        puncher: Puncher,
        dest_ip: Ipv4Addr,
        punch_info: PunchInfo,
        punch_model: PunchModel,
        time: Option<Duration>,
        permit: OwnedSemaphorePermit,
    ) -> anyhow::Result<()> {
        let Some(src_ip) = self.network.ip() else {
            bail!("not ip");
        };
        let packet_crypto = self.packet_crypto.clone();
        let network_code_hash = self.network_code_hash;
        let routes = self.route_table.clone();
        let policy = self.policy.clone();
        let control = self.probe_control.clone();
        self.tasks.spawn(async move {
            let _permit = permit;
            if let Some(time) = time {
                tokio::time::sleep(time).await;
            }
            let stop = async {
                loop {
                    if policy.load().no_punch || routes.p2p_num(&dest_ip) != 0
                        || control.as_ref().is_some_and(|probe| probe.0.reserve.is_some() && probe.active().is_none()) {
                        return;
                    }
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
            };
            let scan = punch_now(
                puncher,
                src_ip,
                dest_ip,
                punch_info,
                punch_model,
                packet_crypto,
                network_code_hash,
            );
            tokio::select! {
                biased;
                _ = stop => {},
                _ = tokio::time::sleep(MAX_PUNCH_DURATION) => {},
                result = scan => if let Err(error) = result { log::warn!("punch send error {error:?}"); },
            }
        });
        Ok(())
    }
}
async fn punch_now(
    puncher: Puncher,
    src_ip: Ipv4Addr,
    dest_ip: Ipv4Addr,
    nat_info: PunchInfo,
    punch_model: PunchModel,
    packet_crypto: PacketCrypto,
    network_code_hash: [u8; NETWORK_CODE_HASH_LEN],
) -> anyhow::Result<()> {
    let packet = build_punch_request(src_ip, dest_ip, &packet_crypto, network_code_hash)?;
    let buf = packet.into_buffer().into_bytes().freeze();
    let punch_info = rustp2p_core::punch::PunchInfo::new(punch_model, nat_info.nat_info);
    puncher
        .punch_now(Some(buf.clone()), buf, punch_info)
        .await?;
    Ok(())
}

fn build_punch_request(
    src_ip: Ipv4Addr,
    dest_ip: Ipv4Addr,
    packet_crypto: &PacketCrypto,
    network_code_hash: [u8; NETWORK_CODE_HASH_LEN],
) -> anyhow::Result<NetPacket<TransmissionBytes>> {
    let mut packet = NetPacket::new(TransmissionBytes::zeroed_size(
        HEAD_LENGTH + network_code_hash.len(),
        packet_crypto.encrypt_reserve(),
    ))?;
    packet.set_msg_type(MsgType::PunchReq);
    packet.set_ttl(1);
    packet.set_src_id(src_ip.into());
    packet.set_dest_id(dest_ip.into());
    packet.set_payload(&network_code_hash)?;
    packet_crypto.encrypt_in_place(&mut packet)?;
    Ok(packet)
}

/// Starts NAT negotiation with identities learned from Gossip. The control
/// packet follows the normal multi-hop route, so a server is not required.
pub async fn gossip_punch_task(
    outbound: BasicOutbound,
    route_table: RouteTable,
    ctx: PunchTaskContext,
) -> anyhow::Result<()> {
    loop {
        tokio::time::sleep(Duration::from_secs(5)).await;
        let Some(src_ip) = ctx.network.ip() else {
            continue;
        };
        let Some(net) = ctx.network.get() else {
            continue;
        };
        if ctx.policy.load().no_punch {
            continue;
        }
        let mut candidates = ctx.node_info_map.list();
        candidates.shuffle(&mut rand::rng());
        candidates.truncate(5);
        for node in candidates {
            let dest_ip = node.ip;
            if !is_other_peer(src_ip, dest_ip)
                || route_table.p2p_num(&dest_ip) != 0
                || !allow_punch(&ctx.policy.load().turn, &dest_ip)
                || !ctx.punch_backoff.should_punch(dest_ip)
            {
                continue;
            }
            let Some(mut self_info) = (ctx.punch_info_getter)(dest_ip) else {
                continue;
            };
            let missing = route_table.missing_punch_policies(&dest_ip, &self_info.punch_model);
            if !has_any_punch_policy(&missing) {
                continue;
            }
            if !ctx.punch_backoff.try_begin(dest_ip) {
                continue;
            }
            self_info.punch_model = missing;
            let payload = self_info.encode();
            let mut packet = NetPacket::new(TransmissionBytes::zeroed_size(
                HEAD_LENGTH + payload.len(),
                outbound.encrypt_reserve(),
            ))?;
            packet.set_msg_type(MsgType::PunchStart1);
            packet.set_ttl(15);
            packet.set_src_id(src_ip.into());
            packet.set_dest_id(dest_ip.into());
            packet.set_payload(&payload)?;
            if let Err(error) = outbound.send_encrypted_packet(net, dest_ip, packet).await {
                log::debug!("gossip punch negotiation failed for {dest_ip}: {error}");
            }
        }
    }
}

fn effective_punch_model(
    rules: &[PunchRule],
    dest_ip: Ipv4Addr,
    peer_model: PunchPolicySet,
) -> Option<(PunchModel, PunchPolicySet)> {
    let local_model = punch_model_for(rules, &dest_ip);
    let effective_policies = intersect_punch_policies(&local_model, &peer_model);
    has_any_punch_policy(&effective_policies)
        .then(|| (local_model & peer_model, effective_policies))
}

fn intersect_punch_policies(left: &PunchPolicySet, right: &PunchPolicySet) -> PunchPolicySet {
    let mut intersection = PunchPolicySet::empty();
    for policy in PUNCH_POLICIES {
        if left.is_match(policy) && right.is_match(policy) {
            intersection.or(policy);
        }
    }
    intersection
}

fn has_any_punch_policy(policies: &PunchPolicySet) -> bool {
    PUNCH_POLICIES
        .into_iter()
        .any(|policy| policies.is_match(policy))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_ip_directions_are_candidates_but_self_is_not() {
        let src = Ipv4Addr::new(10, 26, 0, 2);

        assert!(is_other_peer(src, Ipv4Addr::new(10, 26, 0, 1)));
        assert!(is_other_peer(src, Ipv4Addr::new(10, 26, 0, 3)));
        assert!(!is_other_peer(src, src));
    }

    #[test]
    fn current_punch_request_contains_only_the_16_byte_network_hash() {
        let crypto = PacketCrypto::new_from_str(None).unwrap();
        let expected = network_code_hash("mesh-a");
        let packet = build_punch_request(
            Ipv4Addr::new(10, 26, 0, 2),
            Ipv4Addr::new(10, 26, 0, 3),
            &crypto,
            expected,
        )
        .unwrap();
        assert_eq!(packet.msg_type().unwrap(), MsgType::PunchReq);
        assert_eq!(packet.payload(), expected);
        assert_eq!(packet.payload().len(), 16);
    }

    #[test]
    fn punch_limiter_is_shared_and_releases_capacity() {
        let limiter = PunchLimiter::default();
        let clone = limiter.clone();
        let mut permits = Vec::new();

        for _ in 0..MAX_CONCURRENT_PUNCHES {
            permits.push(limiter.try_acquire().expect("前四个任务应获得许可"));
        }
        assert!(
            clone.try_acquire().is_none(),
            "克隆必须共享同一个全局并发上限"
        );

        permits.pop();

        assert!(
            clone.try_acquire().is_some(),
            "任务结束释放许可后应能立即开始下一轮"
        );
    }

    #[test]
    fn punch_model_uses_local_and_peer_intersection() {
        let rules = vec!["001,IPv4Tcp,IPv6Udp".parse::<PunchRule>().unwrap()];
        let mut peer = PunchPolicySet::empty();
        peer.or(PunchPolicy::IPv4Tcp);
        peer.or(PunchPolicy::IPv4Udp);

        let (effective, effective_policies) = effective_punch_model(
            &rules,
            "001"
                .parse::<crate::connection_id::ConnectionId>()
                .unwrap()
                .transport_key(),
            peer,
        )
        .expect("IPv4Tcp is allowed by both peers");
        assert!(effective.is_match(PunchPolicy::IPv4Tcp));
        assert!(!effective.is_match(PunchPolicy::IPv4Udp));
        assert!(!effective.is_match(PunchPolicy::IPv6Udp));
        assert!(effective_policies.is_match(PunchPolicy::IPv4Tcp));
        assert!(!effective_policies.is_match(PunchPolicy::IPv4Udp));
        assert!(!effective_policies.is_match(PunchPolicy::IPv6Udp));

        let mut incompatible = PunchPolicySet::empty();
        incompatible.or(PunchPolicy::IPv6Tcp);
        assert!(
            effective_punch_model(
                &rules,
                "001"
                    .parse::<crate::connection_id::ConnectionId>()
                    .unwrap()
                    .transport_key(),
                incompatible
            )
            .is_none()
        );
    }
}
