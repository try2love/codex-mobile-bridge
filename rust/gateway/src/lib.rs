mod accounts;
mod api;
mod assets;
mod auth;
mod cloud;
pub use cloud::{CloudConnection, CloudProfile};
#[cfg(target_os = "linux")]
pub use cloud::{CloudEnrollment, CloudRegistration};
mod creation;
#[cfg(target_os = "linux")]
mod harness;
mod lan;
#[cfg(target_os = "linux")]
pub use harness::Command as HarnessCommand;
mod mobile_events;
mod mobile_updates;
mod notifications;
mod preferences;
mod projects;
mod server;
mod terminals;
mod timeline;
mod trust;
mod updates;
mod uploads;
mod workspace;

pub use auth::save_gateway_password;
pub use auth::{AuthDevicesCommand, Pairing, PairingProof};
pub use bridge_app::{RemoteLibraryFactory, WslRemoteLibraryFactory, WslRemoteWriterFactory};
pub use bridge_domain::IpAccessPolicy;
pub use bridge_providers::antigravity::{HookEvent, HookKind};
pub use server::RunningGateway;

pub fn filter_lan_interfaces(
    raw: Vec<bridge_platform::LanInterface>,
) -> Vec<bridge_platform::LanInterface> {
    let rows: Vec<bridge_network::InterfaceRow> = raw
        .iter()
        .map(|row| bridge_network::InterfaceRow::new(&row.name, &row.name, row.addresses.to_vec()))
        .collect();
    let normalized = bridge_network::normalize_rows(&rows);
    let eligible: std::collections::HashSet<std::net::Ipv4Addr> =
        bridge_network::eligible_lan_addresses(&normalized)
            .into_iter()
            .collect();
    raw.into_iter()
        .filter(|row| {
            eligible.contains(&row.id)
                && !bridge_network::is_virtual_interface(&bridge_network::InterfaceRow::new(
                    &row.name,
                    &row.name,
                    row.addresses.to_vec(),
                ))
        })
        .collect()
}

pub fn lan_interfaces() -> std::io::Result<Vec<bridge_platform::LanInterface>> {
    Ok(filter_lan_interfaces(bridge_platform::lan_interfaces()?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;

    fn iface(name: &str, ip: [u8; 4]) -> bridge_platform::LanInterface {
        let addr = Ipv4Addr::from(ip);
        bridge_platform::LanInterface {
            id: addr,
            name: name.into(),
            addresses: [addr],
        }
    }

    #[test]
    fn lan_interfaces_exclude_virtual_prefixes_tokens_and_non_private_addresses() {
        let filtered = filter_lan_interfaces(vec![
            iface("eth0", [192, 168, 1, 20]),
            iface("veth9f02a1", [172, 18, 0, 1]),
            iface("docker0", [172, 17, 0, 1]),
            iface("utun4", [10, 8, 0, 2]),
            iface("virbr0", [192, 168, 122, 1]),
            iface("vEthernet (WSL)", [172, 24, 16, 1]),
            iface("Tailscale Tunnel", [10, 99, 0, 1]),
            iface("en0", [10, 0, 0, 8]),
            iface("eth1", [100, 64, 0, 5]),
        ]);
        let names: Vec<&str> = filtered.iter().map(|row| row.name.as_str()).collect();
        assert_eq!(names, vec!["eth0", "en0"]);
    }
}
