//! Real pinned VNTS and application-core interoperability. No TUN or Bridge relay.
use std::{
    net::{Ipv4Addr, TcpListener, UdpSocket},
    sync::Arc,
    time::Duration,
};
use vnt_core::{
    context::config::Config,
    log_manager::InstanceLog,
    network_info::{ChangeOutcome, RuntimeChange, RuntimeChangeManager},
    tls::verifier::CertValidationMode,
};

fn ports() -> [u16; 2] {
    let mut sockets = Vec::new();
    while sockets.len() < 2 {
        let udp = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        if let Ok(tcp) = TcpListener::bind(udp.local_addr().unwrap()) {
            sockets.push((udp, tcp));
        }
    }
    [
        sockets[0].0.local_addr().unwrap().port(),
        sockets[1].0.local_addr().unwrap().port(),
    ]
}

async fn exchange(direct: bool) {
    let _ = rustls::crypto::ring::default_provider().install_default();
    let ports = ports();
    let mut managers = Vec::new();
    let group = format!("bridge-test-{}-{}", std::process::id(), direct);
    for i in 0..2 {
        let mut config = Config {
            network_code: group.clone(),
            device_id: format!("node-{i}"),
            connection_id: Some(format!("00{}", i + 1).parse().unwrap()),
            password: Some("synthetic-group-secret".into()),
            no_punch: true,
            ..Default::default()
        };
        if direct {
            config.tunnel_addr = vec![(Ipv4Addr::LOCALHOST, ports[i]).into()];
            config.peer_address =
                vec![format!("tcp://127.0.0.1:{}", ports[1 - i]).parse().unwrap()];
        } else {
            config.server_addr = vec![
                std::env::var("VNT_TEST_SERVER")
                    .expect("start pinned VNTS fixture")
                    .parse()
                    .unwrap(),
            ];
            config.cert_mode = std::env::var("VNT_TEST_CERT").unwrap().parse().unwrap();
        }
        let manager =
            RuntimeChangeManager::new(config, None, Arc::new(InstanceLog::new("bridge-fixture")))
                .await
                .unwrap();
        manager.wait_network_ready().await.unwrap();
        managers.push(manager);
    }
    let a = managers[0].api().unwrap();
    let b = managers[1].api().unwrap();
    let peer = b.network().unwrap().ip;
    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            let ready = if direct {
                a.is_direct(&peer)
            } else {
                a.server_node_list()
                    .iter()
                    .any(|s| s.connected && s.client_map.contains_key(&peer))
            };
            if ready {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("nodes never obtained the requested route");
    let ae = a.application_endpoint().unwrap();
    let be = b.application_endpoint().unwrap();
    let (client, host) = tokio::time::timeout(Duration::from_secs(15), async {
        tokio::join!(ae.connect(peer), be.accept())
    })
    .await
    .unwrap();
    let client = client.unwrap();
    let host = host.unwrap().unwrap();
    assert_eq!(a.is_direct(&peer), direct);
    let data = vec![37u8; 20 * 1024 * 1024];
    let expected = data.clone();
    let client_copy = client.clone();
    let sending = tokio::spawn(async move {
        let (mut send, mut recv) = client_copy.open_bi().await.unwrap();
        send.write_all(&data).await.unwrap();
        send.finish().unwrap();
        let mut ack = [0];
        recv.read_exact(&mut ack).await.unwrap();
        assert_eq!(ack, [1]);
    });
    let (mut send, mut recv) = host.accept_bi().await.unwrap();
    // Reading after a delay exercises QUIC receive-window backpressure.
    tokio::time::sleep(Duration::from_millis(200)).await;
    let received = recv.read_to_end(20 * 1024 * 1024 + 1).await.unwrap();
    assert_eq!(received, expected);
    send.write_all(&[1]).await.unwrap();
    send.finish().unwrap();
    tokio::time::timeout(Duration::from_secs(40), sending)
        .await
        .unwrap()
        .unwrap();
    host.send_datagram(bytes::Bytes::from_static(b"reserved-datagram"))
        .unwrap();
    assert_eq!(
        client.read_datagram().await.unwrap().as_ref(),
        b"reserved-datagram"
    );
    let mut jobs = Vec::new();
    for i in 0..8u8 {
        let c = client.clone();
        jobs.push(tokio::spawn(async move {
            let (mut tx, mut rx) = c.open_bi().await.unwrap();
            tx.write_all(&[i]).await.unwrap();
            tx.finish().unwrap();
            let mut reply = [0];
            rx.read_exact(&mut reply).await.unwrap();
            assert_eq!(reply, [i]);
        }));
    }
    for _ in 0..8 {
        let (mut tx, mut rx) = host.accept_bi().await.unwrap();
        let mut value = [0];
        rx.read_exact(&mut value).await.unwrap();
        tx.write_all(&value).await.unwrap();
        tx.finish().unwrap();
    }
    for job in jobs {
        job.await.unwrap();
    }
    assert!(a.traffic_info(&peer).unwrap().tx_bytes >= 20 * 1024 * 1024);
    let (mut tx, _) = client.open_bi().await.unwrap();
    tx.write_all(b"cancel").await.unwrap();
    let (_, mut rx) = host.accept_bi().await.unwrap();
    rx.stop(1u32.into()).unwrap();
    assert!(tx.stopped().await.unwrap().is_some());
    managers[0].stop().await;
    tokio::time::timeout(Duration::from_secs(5), client.closed())
        .await
        .unwrap();
    managers[1].stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn direct_stream_datagram_large_file_concurrency_cancel() {
    exchange(true).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires the verified VNTS v2.0.9 fixture"]
async fn vnts_stream_datagram_large_file_concurrency_cancel() {
    exchange(false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires the verified VNTS v2.0.9 fixture"]
async fn established_stream_moves_from_vnts_to_direct_and_back_without_reconnecting() {
    async fn wait_for(mut ready: impl FnMut() -> bool) {
        tokio::time::timeout(Duration::from_secs(20), async {
            while !ready() {
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        })
        .await
        .expect("VNT route did not become ready");
    }
    let ports = ports();
    let group = format!("bridge-switch-{}", std::process::id());
    let mut managers = Vec::new();
    for (i, port) in ports.into_iter().enumerate() {
        let config = Config {
            network_code: group.clone(),
            device_id: format!("node-{i}"),
            connection_id: Some(format!("00{}", i + 1).parse().unwrap()),
            password: Some("synthetic-route-switch-password".into()),
            no_punch: true,
            tunnel_addr: vec![(Ipv4Addr::LOCALHOST, port).into()],
            server_addr: vec![std::env::var("VNT_TEST_SERVER").unwrap().parse().unwrap()],
            cert_mode: std::env::var("VNT_TEST_CERT").unwrap().parse().unwrap(),
            ..Default::default()
        };
        let manager = RuntimeChangeManager::new(
            config,
            None,
            Arc::new(InstanceLog::new("bridge-switch-fixture")),
        )
        .await
        .unwrap();
        manager.wait_network_ready().await.unwrap();
        managers.push(manager);
    }
    let a = managers[0].api().unwrap();
    let b = managers[1].api().unwrap();
    let peer = b.network().unwrap().ip;
    wait_for(|| {
        a.server_node_list()
            .iter()
            .any(|server| server.connected && server.client_map.contains_key(&peer))
    })
    .await;
    assert!(!a.is_direct(&peer));
    let ae = a.application_endpoint().unwrap();
    let be = b.application_endpoint().unwrap();
    let (client, host) = tokio::join!(ae.connect(peer), be.accept());
    let client = client.unwrap();
    let host = host.unwrap().unwrap();
    let (mut send, mut reply) = client.open_bi().await.unwrap();
    send.write_all(b"relay").await.unwrap();
    let (mut ack, mut recv) = host.accept_bi().await.unwrap();
    let mut first = [0; 5];
    recv.read_exact(&mut first).await.unwrap();
    assert_eq!(&first, b"relay");
    let relayed = a.traffic_info(&peer).unwrap();
    assert!(relayed.relay_tx_bytes > 0 && relayed.direct_tx_bytes == 0);

    // Own the physical direct path so losing it is real socket loss, while the
    // VNTS connection and both application endpoints remain untouched.
    let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .await
        .unwrap();
    let direct_port = listener.local_addr().unwrap().port();
    let direct_path = tokio::spawn(async move {
        let mut connections = tokio::task::JoinSet::new();
        loop {
            let (mut downstream, _) = listener.accept().await.unwrap();
            connections.spawn(async move {
                let mut upstream = tokio::net::TcpStream::connect((Ipv4Addr::LOCALHOST, ports[1]))
                    .await
                    .unwrap();
                let _ = tokio::io::copy_bidirectional(&mut downstream, &mut upstream).await;
            });
        }
    });
    let mut config = managers[0].current_config().await.unwrap();
    config.peer_address = vec![format!("tcp://127.0.0.1:{direct_port}").parse().unwrap()];
    assert_eq!(
        managers[0]
            .apply_change(&RuntimeChange { config })
            .await
            .unwrap(),
        ChangeOutcome::Applied
    );
    wait_for(|| a.is_direct(&peer) && b.is_direct(&a.network().unwrap().ip)).await;
    send.write_all(b"direct").await.unwrap();
    let mut next = [0; 6];
    recv.read_exact(&mut next).await.unwrap();
    assert_eq!(&next, b"direct");
    ack.write_all(b"ok").await.unwrap();
    let mut done = [0; 2];
    reply.read_exact(&mut done).await.unwrap();
    assert_eq!(&done, b"ok");
    let direct = a.traffic_info(&peer).unwrap();
    assert!(direct.direct_tx_bytes > 0 && direct.direct_rx_bytes > 0);
    direct_path.abort();
    let _ = direct_path.await;
    wait_for(|| !a.is_direct(&peer) && !b.is_direct(&a.network().unwrap().ip)).await;
    send.write_all(b"fallback").await.unwrap();
    let mut fallback = [0; 8];
    tokio::time::timeout(Duration::from_secs(8), recv.read_exact(&mut fallback))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(&fallback, b"fallback");
    assert!(a.traffic_info(&peer).unwrap().relay_tx_bytes > direct.relay_tx_bytes);
    assert!(client.close_reason().is_none());
    for mut manager in managers {
        manager.stop().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires the verified VNTS v2.0.9 fixture"]
async fn scheduled_probe_upgrades_an_established_relay_stream_in_place() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio_util::sync::CancellationToken;
    use vnt_core::connection_id::ConnectionId;
    use vnt_core::context::config::{ProbeControl, ProbeDecision};

    async fn wait_for(ready: impl Fn() -> bool) {
        tokio::time::timeout(Duration::from_secs(18), async {
            while !ready() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap();
    }

    // Only synthetic loopback addresses enter NAT discovery in this fixture.
    let stun = tokio::net::UdpSocket::bind((Ipv4Addr::LOCALHOST, 0))
        .await
        .unwrap();
    let stun_addr = stun.local_addr().unwrap().to_string();
    let mut tasks = tokio::task::JoinSet::new();
    tasks.spawn(async move {
        let mut buf = [0; 256];
        while let Ok((size, peer)) = stun.recv_from(&mut buf).await {
            if size < 20 || !peer.ip().is_loopback() {
                continue;
            }
            let mut response = buf[..20].to_vec();
            response[..4].copy_from_slice(&[1, 1, 0, 12]); // BindingResponse, one MAPPED-ADDRESS
            response.extend_from_slice(&[0, 1, 0, 8, 0, 1]);
            response.extend_from_slice(&peer.port().to_be_bytes());
            response.extend_from_slice(&Ipv4Addr::LOCALHOST.octets());
            let _ = stun.send_to(&response, peer).await;
        }
    });
    let mobile_ip = "002".parse::<ConnectionId>().unwrap().transport_key();
    let desktop_ip = "001".parse::<ConnectionId>().unwrap().transport_key();
    let checks = Arc::new(AtomicUsize::new(0));
    let counted = checks.clone();
    let initiator = ProbeControl::initiate(desktop_ip, move || {
        let allowed = counted.fetch_add(1, Ordering::SeqCst) != 0;
        Box::pin(async move {
            ProbeDecision {
                allowed,
                retry_after: Duration::from_secs(if allowed { 3600 } else { 3 }),
            }
        })
    });
    let mut managers = Vec::new();
    for (i, port) in ports().into_iter().enumerate() {
        let config = Config {
            network_code: format!("bridge-probe-{}", std::process::id()),
            device_id: format!("node-{i}"),
            connection_id: Some(format!("00{}", i + 1).parse().unwrap()),
            password: Some("synthetic-scheduled-probe-password".into()),
            tunnel_addr: vec![(Ipv4Addr::LOCALHOST, port).into()],
            server_addr: vec![std::env::var("VNT_TEST_SERVER").unwrap().parse().unwrap()],
            cert_mode: std::env::var("VNT_TEST_CERT").unwrap().parse().unwrap(),
            udp_stun: vec![stun_addr.clone()],
            tcp_stun: vec!["127.0.0.1:1".into()],
            punch_model: vec![format!("00{},IPv4Udp", 2 - i).parse().unwrap()],
            probe_control: Some(if i == 0 {
                ProbeControl::respond(mobile_ip)
            } else {
                initiator.clone()
            }),
            ..Default::default()
        };
        let manager =
            RuntimeChangeManager::new(config, None, Arc::new(InstanceLog::new("probe-fixture")))
                .await
                .unwrap();
        manager.wait_network_ready().await.unwrap();
        managers.push(manager);
    }
    let desktop = managers[0].api().unwrap();
    let mobile = managers[1].api().unwrap();
    wait_for(|| {
        mobile
            .server_node_list()
            .iter()
            .any(|s| s.connected && s.client_map.contains_key(&desktop_ip))
    })
    .await;
    assert!(!mobile.is_direct(&desktop_ip));
    let me = mobile.application_endpoint().unwrap();
    let de = desktop.application_endpoint().unwrap();
    let (phone, host) = tokio::time::timeout(Duration::from_secs(10), async {
        tokio::join!(me.connect(desktop_ip), de.accept())
    })
    .await
    .unwrap();
    let phone = phone.unwrap();
    let host = host.unwrap().unwrap();
    let (mut send, _) = phone.open_bi().await.unwrap();
    send.write_all(b"relay").await.unwrap();
    let (_, mut receive) = host.accept_bi().await.unwrap();
    let mut bytes = [0; 5];
    receive.read_exact(&mut bytes).await.unwrap();
    assert_eq!(&bytes, b"relay");
    tokio::time::sleep(Duration::from_millis(2100)).await;
    assert_eq!(
        checks.load(Ordering::SeqCst),
        0,
        "an inactive phone requested a round"
    );

    let active = CancellationToken::new();
    initiator.enable(active.clone());
    wait_for(|| checks.load(Ordering::SeqCst) == 1).await;
    assert!(!mobile.is_direct(&desktop_ip));
    send.write_all(b"still").await.unwrap();
    receive.read_exact(&mut bytes).await.unwrap();
    assert_eq!(&bytes, b"still");
    wait_for(|| mobile.is_direct(&desktop_ip) && desktop.is_direct(&mobile_ip)).await;
    assert_eq!(checks.load(Ordering::SeqCst), 2);
    send.write_all(b"works").await.unwrap();
    receive.read_exact(&mut bytes).await.unwrap();
    assert_eq!(&bytes, b"works");
    assert!(mobile.traffic_info(&desktop_ip).unwrap().direct_tx_bytes > 0);
    assert!(phone.close_reason().is_none());
    active.cancel();
    for mut manager in managers {
        manager.stop().await;
    }
}

#[test]
fn insecure_tls_is_disabled() {
    assert_eq!(CertValidationMode::default(), CertValidationMode::Standard);
    assert!(
        CertValidationMode::InsecureSkipVerification
            .create_tls_client_config()
            .is_err()
    );
}


#[cfg(feature = "test-fixture")]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires the verified VNTS v2.0.9 fixture"]
async fn mobile_runtime_rebuild_accepts_same_identity_while_old_stream_is_still_held() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let fingerprint=std::env::var("VNT_TEST_CERT").unwrap().trim_start_matches("finger:").to_string();
    let server=format!("{}/v1/transport/connect", std::env::var("VNT_TEST_SERVER").unwrap().trim_end_matches('/'));
    let desktop=bridge_vnt::Settings {scope_id:"synthetic-handover".into(),generation:1,role:"gateway".into(),node:"001".into(),peer:"002".into(),
        group:format!("rebuild{:016}",std::process::id()),secret:"s".repeat(43),credential:"c".repeat(43),server,service:bridge_vnt::MOBILE_SERVICE.into()};
    let phone=bridge_vnt::Settings {role:"mobile".into(),node:"002".into(),peer:"001".into(),..desktop.clone()};
    let desktop=bridge_vnt::Runtime::start_fixture(desktop,&fingerprint).await.unwrap();
    let mut retired=Vec::new();
    for round in 0..3 {
        let started=std::time::Instant::now();
        let mobile=bridge_vnt::Runtime::start_fixture(phone.clone(),&fingerprint).await.unwrap();
        let (mut client,mut host)=tokio::time::timeout(Duration::from_secs(10),async {
            let (a,b)=tokio::join!(mobile.open(),desktop.accept());(a.unwrap(),b.unwrap())
        }).await.unwrap();
        client.write_all(b"handover").await.unwrap();
        let mut bytes=[0;8];host.read_exact(&mut bytes).await.unwrap();assert_eq!(&bytes,b"handover");
        let elapsed=started.elapsed();println!("same_identity_rebuild round={round} elapsed_ms={}",elapsed.as_millis());
        assert!(elapsed<Duration::from_secs(2),"Connection waited for the peer-list heartbeat or QUIC retransmission");
        mobile.close();
        // Outstanding stream owners must not prevent the next network runtime.
        retired.push((mobile,client,host));
    }
    desktop.close();
}
