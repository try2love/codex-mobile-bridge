use super::*;
use crate::RunningGateway;
use axum::{
    Router,
    extract::{State, WebSocketUpgrade},
    routing::get,
};
use bridge_storage::{Directory, Profile};
use std::sync::atomic::AtomicBool;
use tokio::net::{TcpListener, TcpStream};
use tokio_tungstenite::{
    WebSocketStream,
    tungstenite::{Message as Wire, client::IntoClientRequest},
};
use tokio_util::sync::CancellationToken;
type Socket = WebSocketStream<TcpStream>;
async fn read_frame(socket: &mut Socket, binding: Uuid) -> Result<Frame> {
    let Some(Ok(Wire::Binary(bytes))) = timeout(Duration::from_secs(5), socket.next()).await?
    else {
        bail!("fixture connection closed")
    };
    let frame = Frame::decode(&bytes)?;
    ensure!(frame.binding == binding);
    Ok(frame)
}
async fn send(
    socket: &mut Socket,
    cipher: &mut ControlCipher,
    binding: Uuid,
    channel: Uuid,
    value: Value,
) -> Result<()> {
    let mut raw = vec![0];
    raw.extend(serde_json::to_vec(&value)?);
    socket
        .send(Wire::Binary(
            Frame {
                kind: 2,
                binding,
                channel,
                payload: cipher.encrypt(&raw)?,
            }
            .encode()?
            .into(),
        ))
        .await?;
    Ok(())
}
async fn control(socket: &mut Socket, cipher: &mut ControlCipher, binding: Uuid) -> Result<Value> {
    let frame = read_frame(socket, binding).await?;
    let raw = cipher.decrypt(&frame.payload)?;
    ensure!(raw.first() == Some(&0));
    Ok(serde_json::from_slice(&raw[1..])?)
}
#[tokio::test]
async fn mobile_noise_channel_uses_remote_router_and_closes_after_local_revocation() -> Result<()> {
    let root = tempfile::tempdir()?;
    let directory = Directory::open(root.path().join("profile"))?;
    let data = directory.root().to_owned();
    let home = root.path().join("home");
    std::fs::create_dir(&home)?;
    directory.save(&Profile::new(home, 0, "synthetic-test-password")?)?;
    let running = RunningGateway::start(&directory).await?;
    let origin = "https://relay.example.test";
    let account = Uuid::new_v4();
    let gateway = Uuid::new_v4();
    use sha2::{Digest, Sha256};
    let id = hex::encode(Sha256::digest(format!("{origin}\0{account}")));
    let private = [9u8; 32];
    let mobile_private = [7u8; 32];
    let preview = [4u8; 32];
    let mobile_preview = public_key(&[5u8; 32])?;
    let desktop = public_key(&private)?;
    let mobile = public_key(&mobile_private)?;
    let mut binding = MobileBinding {
        id: Uuid::new_v4(),
        gateway_id: gateway,
        installation_id: Uuid::new_v4(),
        gateway_public_key: STANDARD.encode(desktop),
        mobile_public_key: STANDARD.encode(mobile),
        status: "pending".into(),
        access_revision: 0,
        device_revoked: false,
        device_name: "Test phone".into(),
        mobile_online: true,
        replaces_binding_id: String::new(),
    };
    std::fs::write(data.join("cloud-profiles.json"),json!({"version":1,"generation":1,"profiles":{&id:{"config":{"origin":origin,"account_id":account,"gateway_id":gateway,"login":"fixture","enabled":true},"connection_enabled":true,"connection_generation":1}}}).to_string())?;
    let safety = pairing_safety_code(
        origin,
        gateway,
        binding.id,
        &private,
        &mobile,
        &desktop,
        &mobile,
        &public_key(&preview)?,
        &mobile_preview,
    )?;
    {
        let store = AccountStore::open(&data)?;
        store.mobile_proof(
            &id,
            1,
            &binding,
            &STANDARD.encode(mobile_preview),
            "Test phone",
            &safety,
        )?;
        let (_, operation) = store.begin_mobile_access(&id, 1, &binding, true, 0, true)?;
        binding.status = "active".into();
        binding.access_revision = 1;
        store.finish_mobile_access(&id, 1, &binding, operation, true, 0)?;
    }
    let authority = Arc::new(super::super::Authority {
        device: super::super::Device {
            id: gateway,
            account_id: account,
            device_token: "d".repeat(43),
        },
        origin: origin.into(),
        web_origin: origin.into(),
        client: reqwest::Client::new(),
        tls: Arc::new(
            tokio_rustls::rustls::ClientConfig::builder_with_provider(Arc::new(
                tokio_rustls::rustls::crypto::aws_lc_rs::default_provider(),
            ))
            .with_safe_default_protocol_versions()?
            .with_root_certificates(tokio_rustls::rustls::RootCertStore::empty())
            .with_no_client_auth(),
        ),
        helper: PathBuf::new(),
        _helper_file: None,
        service: running.cloud_entry.clone(),
        router: crate::api::router(running.cloud_entry.clone()),
        online: Arc::new(AtomicBool::new(true)),
        generation: CancellationToken::new(),
        streams: Arc::new(tokio::sync::Semaphore::new(64)),
        mobile: Some(Arc::new(Authority {
            root: data.clone(),
            id: id.clone(),
            generation: 1,
            private: Zeroizing::new(private),
            preview: Zeroizing::new(preview),
            events: Arc::new(Events::default()),
        })),
        web_allowed: false,
    });
    let scope = Arc::new(Scope {
        authority,
        id: binding.id,
        generation: 1,
        settings: Value::Null,
        session: Uuid::new_v4(),
        local: String::new(),
        claimed: AtomicBool::new(false),
        done: CancellationToken::new(),
        mobile: true,
    });
    let remote = binding.clone();
    let app = Router::new()
        .route(
            "/wire",
            get(
                move |State(scope): State<Arc<Scope>>, upgrade: WebSocketUpgrade| {
                    let binding = remote.clone();
                    async move {
                        upgrade.protocols(["bridge-noise-v1"]).on_upgrade(
                            move |socket| async move {
                                let _ = serve_admitted(socket, &scope, binding).await;
                            },
                        )
                    }
                },
            ),
        )
        .with_state(scope);
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?;
    let server = tokio::spawn(async move { axum::serve(listener, app).await });
    let mut request = format!("ws://{address}/wire").into_client_request()?;
    request
        .headers_mut()
        .insert("sec-websocket-protocol", "bridge-noise-v1".parse()?);
    let (mut socket, _) =
        tokio_tungstenite::client_async(request, TcpStream::connect(address).await?).await?;
    let open = read_frame(&mut socket, binding.id).await?;
    assert_eq!(open.kind, 1);
    assert_eq!(open.payload, desktop);
    let channel = open.channel;
    let prologue = control_prologue(origin, gateway, binding.id, channel, &desktop, &mobile)?;
    let mut state = handshake(&mobile_private, &desktop, &prologue, true)?;
    socket
        .send(Wire::Binary(
            Frame {
                kind: 2,
                binding: binding.id,
                channel,
                payload: handshake_write(&mut state)?,
            }
            .encode()?
            .into(),
        ))
        .await?;
    let second = read_frame(&mut socket, binding.id).await?;
    handshake_read(&mut state, &second.payload)?;
    let mut cipher = ControlCipher::new(state)?;
    assert_eq!(
        control(&mut socket, &mut cipher, binding.id).await?,
        json!({"kind":"ready"})
    );
    send(
        &mut socket,
        &mut cipher,
        binding.id,
        channel,
        json!({"kind":"key_confirm"}),
    )
    .await?;
    assert_eq!(
        control(&mut socket, &mut cipher, binding.id).await?,
        json!({"kind":"key_confirmed"})
    );
    send(
        &mut socket,
        &mut cipher,
        binding.id,
        channel,
        json!({"kind":"authorize","preview_public_key":STANDARD.encode(mobile_preview)}),
    )
    .await?;
    assert_eq!(
        control(&mut socket, &mut cipher, binding.id).await?["kind"],
        "authorized"
    );
    send(&mut socket,&mut cipher,binding.id,channel,json!({"kind":"request","stream_id":1,"method":"GET","path":"/api/auth","length":0,"content_type":"","headers":{}})).await?;
    send(
        &mut socket,
        &mut cipher,
        binding.id,
        channel,
        json!({"kind":"request_end","stream_id":1}),
    )
    .await?;
    let response = control(&mut socket, &mut cipher, binding.id).await?;
    assert_eq!(response["kind"], "response_start");
    assert_eq!(response["status"], 200);
    send(
        &mut socket,
        &mut cipher,
        binding.id,
        channel,
        json!({"kind":"credit","stream_id":1,"count":4}),
    )
    .await?;
    let mut body = Vec::new();
    loop {
        let frame = read_frame(&mut socket, binding.id).await?;
        let raw = cipher.decrypt(&frame.payload)?;
        if raw.first() == Some(&0) {
            assert_eq!(
                serde_json::from_slice::<Value>(&raw[1..])?["kind"],
                "response_end"
            );
            break;
        }
        ensure!(raw.first() == Some(&1));
        body.extend_from_slice(&raw[9..]);
    }
    assert_eq!(
        serde_json::from_slice::<Value>(&body)?["authenticated"],
        true
    );
    send(
        &mut socket,
        &mut cipher,
        binding.id,
        channel,
        json!({"kind":"response_ack","stream_id":1}),
    )
    .await?;
    let ping = Uuid::new_v4();
    send(
        &mut socket,
        &mut cipher,
        binding.id,
        channel,
        json!({"kind":"ping","stream_id":0,"id":ping}),
    )
    .await?;
    assert_eq!(
        control(&mut socket, &mut cipher, binding.id).await?,
        json!({"kind":"pong","stream_id":0,"id":ping})
    );
    {
        let accounts = AccountStore::open(&data)?;
        accounts.begin_mobile_access(&id, 1, &binding, false, 1, false)?;
    }
    let closed = timeout(Duration::from_secs(4), socket.next()).await?;
    assert!(!matches!(closed, Some(Ok(Wire::Binary(_)))));
    server.abort();
    running.stop().await?;
    Ok(())
}
