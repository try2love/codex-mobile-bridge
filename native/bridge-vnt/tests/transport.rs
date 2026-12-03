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

#[test]
fn insecure_tls_is_disabled() {
    assert_eq!(CertValidationMode::default(), CertValidationMode::Standard);
    assert!(
        CertValidationMode::InsecureSkipVerification
            .create_tls_client_config()
            .is_err()
    );
}
