pub mod connection;
pub mod interfaces;
pub mod retry;

use serde_json::Value;
use std::net::Ipv4Addr;

pub use connection::{
    AdaptationControlRequest, DynamicOriginTracker, FieldValidation, ListenerPlan,
    ListenerPlanInput, NetworkValidationError, ResolvedSshEndpoint, build_listener_plan,
    clean_legacy_http_origins, connections, default_connection_fields, is_public_global_ip,
    lookup_ssh_config, migrate_legacy_interface_records, normalize_ipv6_listeners, origin,
    parse_adaptation_control, parse_saved_adaptation_setting, phone_urls, public_url, public_urls,
    resolve_ssh_endpoint, select_connection, server_ip_url, server_ip_url_for_host,
    ssh_endpoint_identity, validate_adaptation_setting, validate_connections,
    validate_preference_entry,
};
pub use interfaces::{
    IF_TYPE_SOFTWARE_LOOPBACK, IF_TYPE_TUNNEL, InterfaceRow, addresses_for_interfaces,
    eligible_lan_addresses, is_virtual_interface, migrate_addresses_to_interfaces,
    network_signature, normalize_rows, selected_interfaces, valid_ipv4,
};
pub use retry::{
    AttemptOutcome, AttemptToken, ConnectionRetry, HostRetryRegistry, RetryBlocked, RetryClock,
    RetryState, RetryStatus, SSH_RETRY_UNAVAILABLE_MESSAGE,
};

pub fn selected_addresses(value: Option<&Value>) -> Result<Option<Vec<Ipv4Addr>>, String> {
    let Some(value) = value else {
        return Ok(None);
    };
    if value.is_null() {
        return Ok(None);
    }
    let list = value
        .as_array()
        .ok_or_else(|| "请选择有效的局域网 IPv4 地址".to_string())?;
    if list.len() > 256 {
        return Err("请选择有效的局域网 IPv4 地址".into());
    }
    let mut result = Vec::new();
    for item in list {
        let Some(text) = item.as_str() else {
            return Err("请选择有效的局域网 IPv4 地址".into());
        };
        let Ok(address) = text.parse::<Ipv4Addr>() else {
            return Err("请选择有效的局域网 IPv4 地址".into());
        };
        if address.is_loopback()
            || address.is_unspecified()
            || address.is_multicast()
            || address == Ipv4Addr::new(255, 255, 255, 255)
        {
            return Err("请选择有效的局域网 IPv4 地址".into());
        }
        if !result.contains(&address) {
            result.push(address);
        }
    }
    Ok(Some(result))
}

pub fn bindings(preferences: &Value, rows: &[InterfaceRow]) -> Result<Vec<Ipv4Addr>, String> {
    let Some(obj) = preferences.as_object() else {
        return Err("网络配置格式无效".into());
    };
    let lan = obj.get("lan").and_then(Value::as_bool).unwrap_or(false);
    let mut result = vec![Ipv4Addr::LOCALHOST];
    if let Some(selected_value) = obj.get("lanInterfaces") {
        let selected = selected_interfaces(Some(selected_value))?;
        let resolved = match selected {
            None => eligible_lan_addresses(rows),
            Some(ids) => addresses_for_interfaces(rows, &ids),
        };
        if lan {
            result.extend(resolved);
        }
    } else if lan && let Some(addresses) = selected_addresses(obj.get("lanAddresses"))? {
        result.extend(addresses);
    }
    Ok(result)
}
