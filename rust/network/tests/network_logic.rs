use bridge_network::*;
use serde_json::{Map, Value, json};
use std::collections::BTreeSet;
use std::net::{Ipv4Addr, Ipv6Addr};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

fn ip4(value: &str) -> Ipv4Addr {
    value.parse().unwrap()
}

fn ip6(value: &str) -> Ipv6Addr {
    value.parse().unwrap()
}

fn sample_rows() -> Vec<InterfaceRow> {
    vec![
        InterfaceRow::new("en0", "Wi-Fi", vec![ip4("192.168.1.7")]),
        InterfaceRow::new(
            "bridge",
            "Bridge",
            vec![ip4("192.168.1.7"), ip4("10.0.0.2")],
        ),
        InterfaceRow::new("VMnet8", "VMnet8", vec![ip4("192.168.55.1")]),
        InterfaceRow::new("bridge100", "bridge100", vec![ip4("10.211.55.2")]),
        InterfaceRow::new(
            "public",
            "public",
            vec![ip4("203.0.113.7"), ip4("100.64.0.1")],
        ),
    ]
}

fn map_of(value: Value) -> Map<String, Value> {
    value.as_object().unwrap().clone()
}

fn server_entry(updates: Value) -> Map<String, Value> {
    let mut entry = default_connection_fields();
    entry.insert("id".into(), json!("test-server"));
    entry.insert("name".into(), json!("Test"));
    entry.insert("enabled".into(), json!(true));
    entry.insert("accessMode".into(), json!("server"));
    entry.insert("publicUrl".into(), json!("https://codex.example.com"));
    entry.insert("sshAuth".into(), json!("password"));
    entry.insert("sshHost".into(), json!("127.0.0.1"));
    entry.insert("sshUser".into(), json!("test"));
    for (k, v) in updates.as_object().unwrap() {
        entry.insert(k.clone(), v.clone());
    }
    entry
}

#[test]
fn addresses_are_deduplicated_and_sorted_by_interface_identity() {
    let mut rows = sample_rows();
    rows.push(InterfaceRow::new(
        "en0",
        "Wi-Fi",
        vec![ip4("192.168.1.7"), ip4("10.1.2.3")],
    ));
    let normalized = normalize_rows(&rows);
    assert_eq!(
        normalized,
        vec![
            InterfaceRow::new(
                "bridge",
                "Bridge",
                vec![ip4("10.0.0.2"), ip4("192.168.1.7")]
            ),
            InterfaceRow::new("bridge100", "bridge100", vec![ip4("10.211.55.2")]),
            InterfaceRow::new(
                "public",
                "public",
                vec![ip4("100.64.0.1"), ip4("203.0.113.7")]
            ),
            InterfaceRow::new("VMnet8", "VMnet8", vec![ip4("192.168.55.1")]),
            InterfaceRow::new("en0", "Wi-Fi", vec![ip4("192.168.1.7"), ip4("10.1.2.3")]),
        ]
    );
}

#[test]
fn valid_ipv4_and_selected_addresses_reject_reserved_and_non_lan_literals() {
    assert_eq!(valid_ipv4("192.168.1.5"), Some(ip4("192.168.1.5")));
    for bad in [
        "0.0.0.0",
        "127.0.0.1",
        "169.254.1.2",
        "224.0.0.1",
        "255.255.255.255",
        "::1",
        "example.com",
    ] {
        assert_eq!(valid_ipv4(bad), None, "unexpectedly accepted {bad}");
    }

    assert_eq!(selected_addresses(None).unwrap(), None);
    assert_eq!(selected_addresses(Some(&Value::Null)).unwrap(), None);
    assert_eq!(
        selected_addresses(Some(&json!(["192.168.1.5", "172.20.0.1", "192.168.1.5"]))).unwrap(),
        Some(vec![ip4("192.168.1.5"), ip4("172.20.0.1")])
    );

    for invalid in [
        json!("all"),
        json!([1]),
        json!(["0.0.0.0"]),
        json!(["127.0.0.1"]),
        json!(["::1"]),
        json!(["example.com"]),
        json!(["224.0.0.1"]),
        json!(["255.255.255.255"]),
    ] {
        assert!(
            selected_addresses(Some(&invalid)).is_err(),
            "expected error for {invalid}"
        );
    }
}

#[test]
fn interface_selection_virtual_detection_and_bindings_preserve_distinct_scopes() {
    assert_eq!(selected_interfaces(None).unwrap(), None);
    assert_eq!(selected_interfaces(Some(&Value::Null)).unwrap(), None);
    assert_eq!(selected_interfaces(Some(&json!([]))).unwrap(), Some(vec![]));
    assert_eq!(
        selected_interfaces(Some(&json!(["en0", " en0 "]))).unwrap(),
        Some(vec!["en0".to_string()])
    );
    for invalid in [
        json!([1]),
        json!([""]),
        json!(["   "]),
        json!(["x".repeat(257)]),
    ] {
        assert!(selected_interfaces(Some(&invalid)).is_err());
    }

    assert!(is_virtual_interface(&InterfaceRow::new(
        "tun0",
        "Tunnel",
        vec![]
    )));
    assert!(is_virtual_interface(&InterfaceRow::new(
        "Ethernet 2",
        "Hyper-V Virtual Ethernet",
        vec![]
    )));
    assert!(is_virtual_interface(&InterfaceRow {
        id: "guid".into(),
        name: "Ethernet".into(),
        addresses: vec![],
        index: None,
        if_type: Some(IF_TYPE_TUNNEL),
        virtual_: false,
    }));
    assert!(is_virtual_interface(&InterfaceRow::new(
        "vpn0",
        "Corporate VPN",
        vec![]
    )));
    assert!(is_virtual_interface(&InterfaceRow::new(
        "tailscale0",
        "Tailscale",
        vec![]
    )));
    assert!(!is_virtual_interface(&InterfaceRow {
        id: "en0".into(),
        name: "Wi-Fi".into(),
        addresses: vec![],
        index: None,
        if_type: Some(71),
        virtual_: false,
    }));

    let rows = sample_rows();
    assert_eq!(eligible_lan_addresses(&rows), vec![ip4("192.168.1.7")]);

    assert_eq!(
        bindings(&json!({"lan": true}), &rows).unwrap(),
        vec![ip4("127.0.0.1")]
    );
    assert_eq!(
        bindings(&json!({"lan": true, "lanAddresses": []}), &rows).unwrap(),
        vec![ip4("127.0.0.1")]
    );
    assert_eq!(
        bindings(
            &json!({"lan": true, "lanAddresses": ["192.168.1.5", "172.20.0.1"]}),
            &rows
        )
        .unwrap(),
        vec![ip4("127.0.0.1"), ip4("192.168.1.5"), ip4("172.20.0.1")]
    );
    assert_eq!(
        bindings(
            &json!({"lan": false, "lanAddresses": ["192.168.1.5"]}),
            &rows
        )
        .unwrap(),
        vec![ip4("127.0.0.1")]
    );
    assert_eq!(
        bindings(&json!({"lan": true, "lanInterfaces": null}), &rows).unwrap(),
        vec![ip4("127.0.0.1"), ip4("192.168.1.7")]
    );
    assert_eq!(
        bindings(&json!({"lan": true, "lanInterfaces": []}), &rows).unwrap(),
        vec![ip4("127.0.0.1")]
    );
    assert_eq!(
        bindings(&json!({"lan": true, "lanInterfaces": ["en0"]}), &rows).unwrap(),
        vec![ip4("127.0.0.1"), ip4("192.168.1.7")]
    );
    assert_eq!(
        bindings(&json!({"lan": false, "lanInterfaces": ["en0"]}), &rows).unwrap(),
        vec![ip4("127.0.0.1")]
    );
}

#[test]
fn legacy_address_migration_and_record_resume_fail_closed_on_ambiguity() {
    let rows = sample_rows();
    assert_eq!(
        migrate_addresses_to_interfaces(&rows, Some(&[ip4("192.168.1.7")])),
        Some(vec!["en0".to_string()])
    );
    assert_eq!(
        migrate_addresses_to_interfaces(&rows, Some(&[ip4("192.0.2.7")])),
        Some(vec![])
    );
    assert_eq!(migrate_addresses_to_interfaces(&rows, None), None);

    let ambiguous = vec![
        InterfaceRow::new("en0", "Wi-Fi", vec![ip4("192.168.1.7")]),
        InterfaceRow::new("eth0", "Ethernet", vec![ip4("192.168.1.7")]),
    ];
    assert_eq!(
        migrate_addresses_to_interfaces(&ambiguous, Some(&[ip4("192.168.1.7")])),
        Some(vec![])
    );

    let multi = vec![
        InterfaceRow::new("wifi", "Wi-Fi", vec![ip4("192.168.1.7")]),
        InterfaceRow::new("ethernet", "Ethernet", vec![ip4("10.1.2.3")]),
        InterfaceRow::new(
            "bridge0",
            "Bridge",
            vec![ip4("192.168.1.7"), ip4("10.1.2.3")],
        ),
    ];
    assert_eq!(
        migrate_addresses_to_interfaces(
            &multi,
            Some(&[ip4("192.168.1.7"), ip4("10.1.2.3"), ip4("192.168.1.7")])
        ),
        Some(vec!["wifi".into(), "ethernet".into()])
    );

    // Resumed migration borrows peer only when legacy lanAddresses match identically.
    let config = json!({
        "lanAddresses": ["192.168.1.7", "10.1.2.3"],
        "lanInterfaces": ["wifi", "ethernet"]
    });
    let profile = json!({
        "lanAddresses": ["192.168.1.7", "10.1.2.3"]
    });
    let (updated_cfg, updated_profile) =
        migrate_legacy_interface_records(&config, Some(&profile), &[]).unwrap();
    assert!(updated_cfg.is_none());
    assert_eq!(
        updated_profile.unwrap()["lanInterfaces"],
        json!(["wifi", "ethernet"])
    );

    let mismatched_peer_cfg = json!({
        "lanAddresses": ["192.168.1.7"],
        "lanInterfaces": ["wifi"]
    });
    let (_, not_borrowed) =
        migrate_legacy_interface_records(&mismatched_peer_cfg, Some(&profile), &[]).unwrap();
    assert!(not_borrowed.is_none());

    let empty_profile = json!({"lanAddresses": []});
    let auto_cfg = json!({"lanAddresses": [], "lanInterfaces": null});
    let (_, updated_empty) =
        migrate_legacy_interface_records(&auto_cfg, Some(&empty_profile), &multi).unwrap();
    assert_eq!(updated_empty.unwrap()["lanInterfaces"], json!([]));
}

#[test]
fn route_signature_ignores_unrelated_lan_and_adaptation_control_validates_strictly() {
    let mut rows = vec![
        InterfaceRow {
            id: "wifi".into(),
            name: "Wi-Fi".into(),
            addresses: vec![ip4("192.168.1.7")],
            index: Some(7),
            if_type: None,
            virtual_: false,
        },
        InterfaceRow {
            id: "ethernet".into(),
            name: "Ethernet".into(),
            addresses: vec![ip4("10.1.2.3")],
            index: Some(8),
            if_type: None,
            virtual_: false,
        },
    ];
    let route = json!({"type": "default", "index": 7, "gateway": "192.168.1.1"});
    let first = network_signature(&rows, &route);
    rows[1].addresses = vec![ip4("10.1.2.4")];
    assert_eq!(network_signature(&rows, &route), first);
    assert_eq!(
        network_signature(&rows, &json!({})),
        json!({"route": {}, "interfaces": []})
    );

    assert!(parse_saved_adaptation_setting(&json!({})));
    assert!(parse_saved_adaptation_setting(&json!({"enabled": true})));
    assert!(!parse_saved_adaptation_setting(&json!({"enabled": false})));
    assert!(!parse_saved_adaptation_setting(
        &json!({"enabled": "false"})
    ));
    assert!(!parse_saved_adaptation_setting(&json!({"enabled": 1})));
    assert!(!parse_saved_adaptation_setting(&json!([])));

    assert!(validate_adaptation_setting(&json!({"enabled": true})).unwrap());
    assert!(validate_adaptation_setting(&json!({"enabled": 1})).is_err());
    assert!(validate_adaptation_setting(&json!({"enabled": true, "extra": 1})).is_err());

    assert_eq!(
        parse_adaptation_control(&json!({"action": "status"})).unwrap(),
        AdaptationControlRequest::Status
    );
    assert_eq!(
        parse_adaptation_control(&json!({"action": "set", "enabled": false})).unwrap(),
        AdaptationControlRequest::Set(false)
    );
    for bad in [
        json!({}),
        json!({"enabled": true}),
        json!({"action": "set", "enabled": 1}),
        json!({"action": "set", "enabled": true, "extra": true}),
    ] {
        assert!(parse_adaptation_control(&bad).is_err());
    }
}

#[test]
fn origin_canonicalizes_domains_ipv4_and_compressed_ipv6_authorities() {
    assert_eq!(
        origin("https://CODEX.example.com:443/", "https").unwrap(),
        "https://codex.example.com"
    );
    assert_eq!(
        origin("https://192.0.2.42:443", "https").unwrap(),
        "https://192.0.2.42"
    );
    assert_eq!(
        origin("https://192.0.2.42:8443", "https").unwrap(),
        "https://192.0.2.42:8443"
    );
    assert_eq!(
        origin(
            "https://[2001:0DB8:0000:0000:0000:0000:0000:0042]:8443/",
            "https"
        )
        .unwrap(),
        "https://[2001:db8::42]:8443"
    );
    assert_eq!(
        origin("https://[2001:db8::42]:443", "https").unwrap(),
        "https://[2001:db8::42]"
    );
    assert_eq!(
        origin("http://192.168.2.30:80/", "http").unwrap(),
        "http://192.168.2.30"
    );

    for bad in [
        "",
        " https://example.com",
        "http://phone.example.com",
        "https://phone.example.com/path",
        "https://user:password@a.example",
        "https://phone.example.com:99999",
        "https://phone.example.com:0",
        "https://phone.example.com:",
        "https://phone.example.com/?token=x",
        "https://phone.example.com?",
        "https://phone.example.com#",
        "https://x;evil",
        "https://2001:db8::42",
        "https://[fe80::42%25eth0]",
        "https://[fe80::42%eth0]",
    ] {
        assert!(origin(bad, "https").is_err(), "unexpectedly accepted {bad}");
    }
}

#[test]
fn connection_validation_enforces_ssh_nas_tailscale_cloudflare_and_uniqueness_rules() {
    let ssh_config = r#"
Host my-public
    HostName 93.184.216.34
    User ubuntu
    Port 2222
    IdentityFile ~/.ssh/id_ed25519

Host jump-box
    HostName 93.184.216.35
    ProxyJump bastion
"#;

    let endpoint = resolve_ssh_endpoint(
        &map_of(json!({"sshAuth": "config", "sshTarget": "my-public"})),
        Some(ssh_config),
        "localuser",
    )
    .unwrap();
    assert_eq!(
        endpoint,
        ResolvedSshEndpoint {
            host: "93.184.216.34".into(),
            port: 2222,
            user: "ubuntu".into(),
            key: "~/.ssh/id_ed25519".into(),
        }
    );
    assert_eq!(ssh_endpoint_identity(&endpoint), "93.184.216.34:2222");

    assert!(
        resolve_ssh_endpoint(
            &map_of(json!({"sshAuth": "config", "sshTarget": "jump-box"})),
            Some(ssh_config),
            "localuser",
        )
        .is_err()
    );

    // Blank publicUrl derives https://<public-ip> for literal public IP SSH hosts, rejects private/domain.
    let derived = validate_preference_entry(
        &map_of(json!({
            "accessMode": "server",
            "sshAuth": "config",
            "sshTarget": "my-public",
            "publicUrl": ""
        })),
        Some(ssh_config),
    )
    .unwrap();
    assert_eq!(derived["publicUrl"], json!("https://93.184.216.34"));

    for non_public in [
        "127.0.0.1",
        "192.168.1.10",
        "100.64.0.1",
        "example.com",
        "fe80::1",
    ] {
        assert!(
            server_ip_url_for_host(non_public).is_err(),
            "unexpectedly accepted {non_public}"
        );
    }
    assert_eq!(
        server_ip_url_for_host("2606:4700:4700::1111").unwrap(),
        "https://[2606:4700:4700::1111]"
    );

    // NAS validation requires lan=true, matching port, and non-loopback upstream.
    let good_nas = map_of(json!({
        "accessMode": "nas",
        "lan": true,
        "port": 8787,
        "publicUrl": "https://codex.example.com:8443",
        "proxyUpstream": "http://192.168.2.30:8787"
    }));
    assert!(validate_preference_entry(&good_nas, None).is_ok());

    for bad_nas in [
        json!({"lan": false}),
        json!({"proxyUpstream": "http://127.0.0.1:8787"}),
        json!({"proxyUpstream": "http://localhost:8787"}),
        json!({"proxyUpstream": "http://[::1]:8787"}),
        json!({"proxyUpstream": "http://192.168.2.30:80"}),
    ] {
        let mut candidate = good_nas.clone();
        for (k, v) in bad_nas.as_object().unwrap() {
            candidate.insert(k.clone(), v.clone());
        }
        assert!(validate_preference_entry(&candidate, None).is_err());
    }

    // Tailscale validation
    let good_ts = map_of(json!({
        "accessMode": "tailscale",
        "tailscaleMode": "funnel",
        "tailscalePort": 8443,
        "tailscaleNodeId": "node_123-abc",
        "publicUrl": "https://my-pc.tailnet-1a.ts.net:8443"
    }));
    assert!(validate_preference_entry(&good_ts, None).is_ok());
    let mut wrong_ts_port = good_ts.clone();
    wrong_ts_port.insert("publicUrl".into(), json!("https://my-pc.tailnet-1a.ts.net"));
    assert!(validate_preference_entry(&wrong_ts_port, None).is_err());

    // Multi-connection validation attaches field + connectionId and rejects duplicate quick/url/forward.
    let bad_multi = map_of(json!({
        "lan": false,
        "port": 8787,
        "connections": [
            Value::Object(server_entry(json!({"id": "good", "accessMode": "cloudflare"}))),
            Value::Object(server_entry(json!({
                "id": "bad",
                "accessMode": "cloudflare",
                "publicUrl": "https://wrong.example/path"
            }))),
        ]
    }));
    let err = validate_connections(&bad_multi, None).unwrap_err();
    assert_eq!(
        err.validation,
        Some(FieldValidation {
            field: "publicUrl".into(),
            connection_id: Some("bad".into()),
        })
    );

    let dup_forward = map_of(json!({
        "lan": false,
        "port": 8787,
        "connections": [
            Value::Object(server_entry(json!({"id": "s1", "publicUrl": "https://a.example.com"}))),
            Value::Object(server_entry(json!({"id": "s2", "publicUrl": "https://b.example.com"}))),
        ]
    }));
    let err = validate_connections(&dup_forward, None).unwrap_err();
    assert_eq!(
        err.validation,
        Some(FieldValidation {
            field: "sshRemotePort".into(),
            connection_id: Some("s2".into()),
        })
    );
}

#[test]
fn listener_plan_and_dynamic_origin_tracker_preserve_auth_and_origin_boundaries() {
    let rows = sample_rows();
    let prefs = map_of(json!({
        "lanInterfaces": ["en0"],
        "connections": [
            {
                "id": "ext",
                "enabled": true,
                "accessMode": "external",
                "publicUrl": "https://[2001:0DB8:0000:0000:0000:0000:0000:0042]:8443/"
            }
        ]
    }));
    let ipv6_args = vec!["0:0:0:0:0:0:0:1".into(), "::1".into(), "::".into()];
    let extra_origins = vec!["https://192.0.2.42:443".into()];
    let plan = build_listener_plan(&ListenerPlanInput {
        port: 8787,
        lan: true,
        auth_mode: "password",
        listen_ipv6: &ipv6_args,
        extra_origins: &extra_origins,
        saved_origins: &[],
        preferences: &prefs,
        rows: &rows,
        ssh_config_text: None,
    })
    .unwrap();
    assert_eq!(plan.ipv6_listeners, vec![ip6("::1"), ip6("::")]);
    assert_eq!(plan.startup_ipv4_bindings, vec![ip4("127.0.0.1")]);
    assert!(plan.origins.contains(&"http://127.0.0.1:8787".to_string()));
    assert!(plan.origins.contains(&"http://localhost:8787".to_string()));
    assert!(
        plan.origins
            .contains(&"http://192.168.1.7:8787".to_string())
    );
    assert!(plan.origins.contains(&"http://[::1]:8787".to_string()));
    assert!(plan.origins.contains(&"https://192.0.2.42".to_string()));
    assert!(
        plan.origins
            .contains(&"https://[2001:db8::42]:8443".to_string())
    );
    assert!(!plan.origins.contains(&"http://[::]:8787".to_string()));

    // Non-loopback IPv6 and Tailscale Funnel require password auth.
    let empty_prefs = Map::new();
    assert!(
        build_listener_plan(&ListenerPlanInput {
            port: 8787,
            lan: false,
            auth_mode: "none",
            listen_ipv6: &["::".into()],
            extra_origins: &[],
            saved_origins: &[],
            preferences: &empty_prefs,
            rows: &[],
            ssh_config_text: None,
        })
        .is_err()
    );
    assert!(
        build_listener_plan(&ListenerPlanInput {
            port: 8787,
            lan: false,
            auth_mode: "none",
            listen_ipv6: &["::1".into()],
            extra_origins: &[],
            saved_origins: &[],
            preferences: &empty_prefs,
            rows: &[],
            ssh_config_text: None,
        })
        .is_ok()
    );

    let funnel_prefs = map_of(json!({
        "connections": [{
            "id": "ts",
            "enabled": true,
            "accessMode": "tailscale",
            "tailscaleMode": "funnel",
            "tailscalePort": 443,
            "tailscaleNodeId": "node1",
            "publicUrl": "https://box.tailnet.ts.net"
        }]
    }));
    assert!(
        build_listener_plan(&ListenerPlanInput {
            port: 8787,
            lan: false,
            auth_mode: "none",
            listen_ipv6: &[],
            extra_origins: &[],
            saved_origins: &[],
            preferences: &funnel_prefs,
            rows: &[],
            ssh_config_text: None,
        })
        .is_err()
    );

    // DynamicOriginTracker removes stale LAN HTTP origins while keeping loopback and fixed HTTPS origins.
    let mut origins: BTreeSet<String> = [
        "http://127.0.0.1:8787",
        "http://192.168.1.99:8787",
        "https://fixed.example.com",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect();
    let mut hosts: BTreeSet<String> = ["127.0.0.1:8787", "192.168.1.99:8787", "fixed.example.com"]
        .into_iter()
        .map(str::to_owned)
        .collect();

    let mut tracker = DynamicOriginTracker::new(8787, &mut origins, &mut hosts);
    assert!(!origins.contains("http://192.168.1.99:8787"));
    assert!(origins.contains("http://127.0.0.1:8787"));
    assert!(origins.contains("https://fixed.example.com"));

    tracker.set_addresses(&[ip4("192.168.1.7")], &mut origins, &mut hosts);
    assert!(origins.contains("http://192.168.1.7:8787"));
    assert!(hosts.contains("192.168.1.7:8787"));

    tracker.set_addresses(&[ip4("192.168.1.8")], &mut origins, &mut hosts);
    assert!(!origins.contains("http://192.168.1.7:8787"));
    assert!(!hosts.contains("192.168.1.7:8787"));
    assert!(origins.contains("http://192.168.1.8:8787"));
    assert!(origins.contains("https://fixed.example.com"));
}

struct FakeClock {
    base: Instant,
    offset_secs: AtomicU64,
}

impl FakeClock {
    fn new(initial: u64) -> Self {
        Self {
            base: Instant::now(),
            offset_secs: AtomicU64::new(initial),
        }
    }

    fn advance(&self, seconds: u64) {
        self.offset_secs.fetch_add(seconds, Ordering::SeqCst);
    }
}

impl RetryClock for FakeClock {
    fn now(&self) -> Instant {
        self.base + Duration::from_secs(self.offset_secs.load(Ordering::SeqCst))
    }

    fn wall_seconds(&self) -> f64 {
        self.offset_secs.load(Ordering::SeqCst) as f64
    }
}

#[test]
fn connection_retry_matches_backoff_single_flight_generation_and_host_isolation() {
    let clock = Arc::new(FakeClock::new(100));
    let retry = ConnectionRetry::with_clock(clock.clone(), Arc::new(|_, _| 1.0));
    assert_eq!(retry.status().state, RetryState::Unknown);

    for expected in [30, 60, 120, 240, 480, 600, 600] {
        let token = retry.begin(false).unwrap();
        retry.finish(token, AttemptOutcome::TransportFailure);
        assert_eq!(retry.status().retry_after_seconds, expected);
        assert_eq!(retry.begin(false).unwrap_err(), RetryBlocked);
        assert_eq!(retry.check().unwrap_err(), RetryBlocked);
        clock.advance(expected);
    }

    // Due probe is single-flight across readers.
    let probe = retry.begin(false).unwrap();
    assert_eq!(retry.status().state, RetryState::Checking);
    assert_eq!(retry.begin(false).unwrap_err(), RetryBlocked);
    retry.finish(probe, AttemptOutcome::Success);
    assert_eq!(retry.status().state, RetryState::Online);
    assert_eq!(retry.status().failures, 0);

    // ApplicationError resets transport failure state because SSH itself was reachable.
    let fail = retry.begin(false).unwrap();
    retry.finish(fail, AttemptOutcome::TransportFailure);
    assert_eq!(retry.status().state, RetryState::Offline);
    let manual = retry.begin(true).unwrap();
    retry.finish(manual, AttemptOutcome::ApplicationError);
    assert_eq!(retry.status().state, RetryState::Online);

    // Failure ignores old concurrent success.
    let slow = retry.begin(false).unwrap();
    let failed = retry.begin(false).unwrap();
    retry.finish(failed, AttemptOutcome::TransportFailure);
    retry.finish(slow, AttemptOutcome::Success);
    assert_eq!(retry.status().state, RetryState::Offline);

    // Manual success ignores an older inflight failure.
    let fresh = ConnectionRetry::with_clock(clock.clone(), Arc::new(|_, _| 1.0));
    let old = fresh.begin(false).unwrap();
    let manual_probe = fresh.begin(true).unwrap();
    fresh.finish(manual_probe, AttemptOutcome::Success);
    fresh.finish(old, AttemptOutcome::TransportFailure);
    assert_eq!(fresh.status().state, RetryState::Online);

    // HostRetryRegistry isolates per-alias backoff while sharing within the same alias.
    let registry = HostRetryRegistry::with_clock(clock, Arc::new(|_, _| 1.0));
    let a1 = registry.connection("offline-host");
    let a2 = registry.connection("offline-host");
    let b = registry.connection("online-host");
    let tok = a1.begin(false).unwrap();
    a1.finish(tok, AttemptOutcome::TransportFailure);
    assert!(a2.check().is_err());
    assert!(b.check().is_ok());
}
