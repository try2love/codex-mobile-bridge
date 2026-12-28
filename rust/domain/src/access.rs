use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::net::IpAddr;

const MAX_IPS_PER_LIST: usize = 256;

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct IpAccessPolicy {
    pub allowlist_enabled: bool,
    pub allowlist: Vec<IpAddr>,
    pub blocklist: Vec<IpAddr>,
    pub trusted_proxies: Vec<IpAddr>,
}

impl IpAccessPolicy {
    pub fn normalize(mut self) -> Result<Self, AccessPolicyError> {
        self.allowlist = normalize_list(self.allowlist)?;
        self.blocklist = normalize_list(self.blocklist)?;
        self.trusted_proxies = normalize_list(self.trusted_proxies)?;
        self.validate()?;
        Ok(self)
    }

    pub fn validate(&self) -> Result<(), AccessPolicyError> {
        validate_list(&self.allowlist)?;
        validate_list(&self.blocklist)?;
        validate_list(&self.trusted_proxies)?;
        if self.allowlist_enabled && self.allowlist.is_empty() {
            return Err(AccessPolicyError(
                "an enabled IP allowlist must contain at least one address",
            ));
        }
        Ok(())
    }

    pub fn permits(&self, address: IpAddr) -> bool {
        let address = normalize_address(address);
        if contains_address(&self.blocklist, address) {
            return false;
        }
        !self.allowlist_enabled || contains_address(&self.allowlist, address)
    }

    pub fn is_trusted_proxy(&self, address: IpAddr) -> bool {
        contains_address(&self.trusted_proxies, normalize_ip(address))
    }
}

pub fn normalize_ip(address: IpAddr) -> IpAddr {
    normalize_address(address)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AccessPolicyError(pub &'static str);

impl std::fmt::Display for AccessPolicyError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.0)
    }
}

impl std::error::Error for AccessPolicyError {}

fn normalize_list(addresses: Vec<IpAddr>) -> Result<Vec<IpAddr>, AccessPolicyError> {
    if addresses.len() > MAX_IPS_PER_LIST {
        return Err(AccessPolicyError("an IP address list exceeds its limit"));
    }
    let mut seen = HashSet::with_capacity(addresses.len());
    let mut normalized = Vec::with_capacity(addresses.len());
    for address in addresses {
        let address = normalize_address(address);
        if !seen.insert(address) {
            return Err(AccessPolicyError("an IP address list contains duplicates"));
        }
        normalized.push(address);
    }
    Ok(normalized)
}

fn validate_list(addresses: &[IpAddr]) -> Result<(), AccessPolicyError> {
    if addresses.len() > MAX_IPS_PER_LIST {
        return Err(AccessPolicyError("an IP address list exceeds its limit"));
    }
    let mut seen = HashSet::with_capacity(addresses.len());
    for address in addresses.iter().copied().map(normalize_address) {
        if !seen.insert(address) {
            return Err(AccessPolicyError("an IP address list contains duplicates"));
        }
    }
    Ok(())
}

fn contains_address(addresses: &[IpAddr], address: IpAddr) -> bool {
    addresses
        .iter()
        .copied()
        .map(normalize_address)
        .any(|candidate| candidate == address)
}

fn normalize_address(address: IpAddr) -> IpAddr {
    match address {
        IpAddr::V6(address) => address
            .to_ipv4_mapped()
            .map(IpAddr::V4)
            .unwrap_or(IpAddr::V6(address)),
        IpAddr::V4(address) => IpAddr::V4(address),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::net::Ipv6Addr;

    fn ip(value: &str) -> IpAddr {
        value.parse().unwrap()
    }

    #[test]
    fn blocklist_takes_precedence_over_allowlist() {
        let policy = IpAccessPolicy {
            allowlist_enabled: true,
            allowlist: vec![ip("192.0.2.7"), ip("2001:db8::1")],
            blocklist: vec![ip("192.0.2.7")],
            trusted_proxies: Vec::new(),
        };

        assert!(!policy.permits(ip("192.0.2.7")));
        assert!(policy.permits(ip("2001:db8::1")));
        assert!(!policy.permits(ip("192.0.2.8")));
    }

    #[test]
    fn disabled_allowlist_allows_unlisted_addresses_unless_blocked() {
        let policy = IpAccessPolicy {
            blocklist: vec![ip("192.0.2.7")],
            ..IpAccessPolicy::default()
        };

        assert!(policy.permits(ip("192.0.2.8")));
        assert!(!policy.permits(ip("192.0.2.7")));
    }

    #[test]
    fn normalizes_ipv4_mapped_ipv6_addresses() {
        let policy = IpAccessPolicy {
            allowlist_enabled: true,
            allowlist: vec![ip("::ffff:192.0.2.7")],
            ..IpAccessPolicy::default()
        }
        .normalize()
        .unwrap();

        assert_eq!(policy.allowlist, vec![ip("192.0.2.7")]);
        assert!(policy.permits(ip("::ffff:192.0.2.7")));
        assert!(policy.permits(ip("192.0.2.7")));
    }

    #[test]
    fn rejects_empty_enabled_allowlist_and_duplicate_normalized_addresses() {
        let empty = IpAccessPolicy {
            allowlist_enabled: true,
            ..IpAccessPolicy::default()
        };
        assert!(empty.validate().is_err());

        let duplicate = IpAccessPolicy {
            allowlist: vec![ip("192.0.2.7"), ip("::ffff:192.0.2.7")],
            ..IpAccessPolicy::default()
        };
        assert!(duplicate.validate().is_err());
        assert!(duplicate.normalize().is_err());
    }

    #[test]
    fn rejects_oversized_lists_and_non_address_input() {
        let oversized = IpAccessPolicy {
            allowlist: (1..=257)
                .map(|value| IpAddr::V6(Ipv6Addr::from(value)))
                .collect(),
            ..IpAccessPolicy::default()
        };
        assert!(oversized.validate().is_err());

        for value in [
            json!({"allowlist":["192.0.2.0/24"]}),
            json!({"trustedProxies":["::1%eth0"]}),
        ] {
            assert!(serde_json::from_value::<IpAccessPolicy>(value).is_err());
        }
    }

    #[test]
    fn trusted_proxy_membership_is_exact_and_serializes_with_camel_case_fields() {
        let policy = IpAccessPolicy {
            trusted_proxies: vec![ip("::ffff:192.0.2.7")],
            ..IpAccessPolicy::default()
        };

        assert!(policy.is_trusted_proxy(ip("192.0.2.7")));
        assert!(!policy.is_trusted_proxy(ip("192.0.2.8")));
        assert_eq!(
            serde_json::to_value(policy).unwrap(),
            json!({
                "allowlistEnabled": false,
                "allowlist": [],
                "blocklist": [],
                "trustedProxies": ["::ffff:192.0.2.7"]
            })
        );
    }
}
