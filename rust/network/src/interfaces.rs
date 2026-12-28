use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::cmp::Ordering;
use std::collections::HashSet;
use std::net::Ipv4Addr;

pub const IF_TYPE_SOFTWARE_LOOPBACK: u32 = 24;
pub const IF_TYPE_TUNNEL: u32 = 131;

const VIRTUAL_PREFIXES: &[&str] = &[
    "bridge",
    "vmenet",
    "vmnet",
    "veth",
    "virbr",
    "docker",
    "utun",
    "tun",
    "tap",
    "wg",
    "awdl",
    "llw",
    "anpi",
    "ap1",
    "lo",
    "vethernet",
    "zerotier",
];
const VIRTUAL_TOKENS: &[&str] = &[
    "virtual",
    "vmware",
    "virtualbox",
    "hyper-v",
    "wsl",
    "docker",
    "tap",
    "tun",
    "wireguard",
    "vpn",
    "tailscale",
    "openvpn",
];

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct InterfaceRow {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub addresses: Vec<Ipv4Addr>,
    #[serde(default)]
    pub index: Option<u32>,
    #[serde(default, rename = "if_type")]
    pub if_type: Option<u32>,
    #[serde(default, rename = "virtual")]
    pub virtual_: bool,
}

impl InterfaceRow {
    pub fn new(id: impl Into<String>, name: impl Into<String>, addresses: Vec<Ipv4Addr>) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            addresses,
            index: None,
            if_type: None,
            virtual_: false,
        }
    }
}

pub fn valid_ipv4(value: &str) -> Option<Ipv4Addr> {
    let address: Ipv4Addr = value.parse().ok()?;
    if address.is_loopback()
        || address.is_unspecified()
        || address.is_multicast()
        || address.is_link_local()
        || address == Ipv4Addr::new(255, 255, 255, 255)
    {
        return None;
    }
    Some(address)
}

fn private_lan(address: Ipv4Addr) -> bool {
    let [a, b, _, _] = address.octets();
    a == 10 || (a == 172 && (16..=31).contains(&b)) || (a == 192 && b == 168)
}

pub(crate) fn address_sort(a: &Ipv4Addr, b: &Ipv4Addr) -> Ordering {
    a.octets().cmp(&b.octets())
}

pub fn normalize_rows(rows: &[InterfaceRow]) -> Vec<InterfaceRow> {
    let mut result: Vec<InterfaceRow> = Vec::new();
    for row in rows {
        let id = row.id.trim().to_string();
        let name = if row.name.trim().is_empty() {
            if id.is_empty() { "unknown" } else { &id }
        } else {
            row.name.trim()
        }
        .to_string();
        let mut addresses = Vec::new();
        for candidate in &row.addresses {
            if let Some(valid) = valid_ipv4(&candidate.to_string())
                && !addresses.contains(&valid)
            {
                addresses.push(valid);
            }
        }
        if let Some(existing) = result
            .iter_mut()
            .find(|item| item.id == id && item.name == name)
        {
            for addr in addresses {
                if !existing.addresses.contains(&addr) {
                    existing.addresses.push(addr);
                }
            }
            continue;
        }
        addresses.sort_by(address_sort);
        result.push(InterfaceRow {
            id,
            name,
            addresses,
            index: row.index,
            if_type: row.if_type,
            virtual_: row.virtual_,
        });
    }
    result.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| a.id.cmp(&b.id))
            .then_with(|| a.addresses.first().cmp(&b.addresses.first()))
    });
    result
}

pub fn is_virtual_interface(row: &InterfaceRow) -> bool {
    if row.virtual_
        || matches!(
            row.if_type,
            Some(IF_TYPE_SOFTWARE_LOOPBACK | IF_TYPE_TUNNEL)
        )
    {
        return true;
    }
    let identity = format!("{} {}", row.id, row.name).to_lowercase();
    if VIRTUAL_PREFIXES
        .iter()
        .any(|prefix| identity.starts_with(prefix))
    {
        return true;
    }
    let tokens = identity
        .replace(['-', '_'], " ")
        .split_whitespace()
        .map(str::to_owned)
        .collect::<HashSet<_>>();
    VIRTUAL_TOKENS.iter().any(|token| tokens.contains(*token))
        || identity.contains("vmware")
        || identity.contains("virtualbox")
}

pub fn eligible_lan_addresses(rows: &[InterfaceRow]) -> Vec<Ipv4Addr> {
    let mut result = Vec::new();
    for row in rows {
        if is_virtual_interface(row) {
            continue;
        }
        for address in &row.addresses {
            let Some(address) = valid_ipv4(&address.to_string()) else {
                continue;
            };
            if private_lan(address) && !result.contains(&address) {
                result.push(address);
            }
        }
    }
    result.sort_by(address_sort);
    result
}

pub fn selected_interfaces(value: Option<&Value>) -> Result<Option<Vec<String>>, String> {
    let Some(value) = value else {
        return Ok(None);
    };
    if value.is_null() {
        return Ok(None);
    }
    let list = value
        .as_array()
        .ok_or_else(|| "请选择有效的局域网网卡".to_string())?;
    if list.len() > 256 {
        return Err("请选择有效的局域网网卡".into());
    }
    let mut result = Vec::new();
    for item in list {
        let raw = item
            .as_str()
            .ok_or_else(|| "请选择有效的局域网网卡".to_string())?;
        let trimmed = raw.trim();
        if trimmed.is_empty() || raw.chars().count() > 256 {
            return Err("请选择有效的局域网网卡".into());
        }
        if !result.iter().any(|existing| existing == trimmed) {
            result.push(trimmed.to_string());
        }
    }
    Ok(Some(result))
}

pub fn migrate_addresses_to_interfaces(
    rows: &[InterfaceRow],
    value: Option<&[Ipv4Addr]>,
) -> Option<Vec<String>> {
    let value = value?;
    let mut result = Vec::new();
    let mut seen_addresses = HashSet::new();
    for address in value.iter().copied() {
        if !seen_addresses.insert(address) {
            continue;
        }
        let matches = rows
            .iter()
            .filter(|row| !row.id.is_empty() && row.addresses.contains(&address))
            .collect::<Vec<_>>();
        let mut ids = matches
            .iter()
            .map(|row| row.id.as_str())
            .collect::<HashSet<_>>();
        if ids.len() != 1 {
            ids = matches
                .iter()
                .filter(|row| !is_virtual_interface(row))
                .map(|row| row.id.as_str())
                .collect();
        }
        if ids.len() != 1 {
            return Some(Vec::new());
        }
        let id = (*ids.iter().next().unwrap()).to_string();
        if !result.contains(&id) {
            result.push(id);
        }
    }
    Some(result)
}

pub fn addresses_for_interfaces(rows: &[InterfaceRow], identifiers: &[String]) -> Vec<Ipv4Addr> {
    let selected = identifiers.iter().collect::<HashSet<_>>();
    let mut result = rows
        .iter()
        .filter(|row| selected.contains(&row.id))
        .flat_map(|row| row.addresses.iter().copied())
        .collect::<Vec<_>>();
    result.sort_by(address_sort);
    result.dedup();
    result
}

pub fn network_signature(rows: &[InterfaceRow], route: &Value) -> Value {
    let route_interface = route
        .get("interface")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty());
    let route_index = route
        .get("index")
        .and_then(Value::as_u64)
        .and_then(|v| u32::try_from(v).ok());
    let interfaces = rows
        .iter()
        .filter(|row| {
            !is_virtual_interface(row)
                && ((route_interface.is_some() && Some(row.id.as_str()) == route_interface)
                    || (route_index.is_some() && row.index == route_index))
        })
        .map(|row| {
            json!({
                "id": row.id,
                "name": row.name,
                "addresses": row.addresses,
                "if_type": row.if_type,
                "index": row.index,
            })
        })
        .collect::<Vec<_>>();
    let route_snapshot = if route.is_null() {
        json!({})
    } else {
        route.clone()
    };
    json!({
        "interfaces": interfaces,
        "route": route_snapshot,
    })
}
