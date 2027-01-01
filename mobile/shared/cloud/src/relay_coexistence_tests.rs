//! Synthetic business streams exercise shared Noise sessions and scope lifetime.
//! VNT interoperability is covered by native/bridge-vnt; this fixture never registers a legacy relay.
use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use futures_util::{SinkExt, StreamExt};
use std::sync::{Mutex, atomic::{AtomicBool, AtomicUsize, Ordering}};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_tungstenite::{WebSocketStream, tungstenite::{Message, handshake::server::{Request, Response}}};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

static BUSINESS: std::sync::LazyLock<Mutex<BTreeMap<String, String>>> = std::sync::LazyLock::new(|| Mutex::new(BTreeMap::new()));
pub(crate) async fn business_stream(settings: &bridge_vnt::Settings) -> Option<crate::error::Result<TcpStream>> {
    let address = BUSINESS.lock().unwrap().get(&settings.group).cloned()?;
    Some(TcpStream::connect(address).await.map_err(|_| crate::error::BridgeError::Network))
}
type Socket = WebSocketStream<TcpStream>;
struct MockRelay {
    origin: String,
    gateway: Uuid,
    account: String,
    installation: String,
    accepts: AtomicUsize,
    replaced: AtomicUsize,
    writes: AtomicUsize,
    write_seen: tokio::sync::Notify,
    ping_seen: tokio::sync::Notify,
    active: Mutex<BTreeMap<Uuid, (Uuid, CancellationToken)>>,
    current: Mutex<Option<Uuid>>,
    online: AtomicBool,
    directory_available: AtomicBool,
    notice_changed: tokio::sync::Notify,
    notice_snapshot_stall: AtomicBool,
    notice_snapshot_seen: tokio::sync::Notify,
    notice_snapshot_release: tokio::sync::Notify,
    stop: CancellationToken,
}
impl MockRelay {
    async fn start() -> Arc<Self> {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let mock = Arc::new(Self {
            origin: format!("http://{}", listener.local_addr().unwrap()),
            gateway: Uuid::new_v4(),
            account: Uuid::new_v4().to_string(),
            installation: Uuid::new_v4().to_string(),
            accepts: AtomicUsize::new(0),
            replaced: AtomicUsize::new(0),
            writes: AtomicUsize::new(0),
            write_seen: tokio::sync::Notify::new(),
            ping_seen: tokio::sync::Notify::new(),
            active: Mutex::new(BTreeMap::new()),
            current: Mutex::new(None),
            online: AtomicBool::new(true),
            directory_available: AtomicBool::new(true),
            notice_changed: tokio::sync::Notify::new(),
            notice_snapshot_stall: AtomicBool::new(false),
            notice_snapshot_seen: tokio::sync::Notify::new(),
            notice_snapshot_release: tokio::sync::Notify::new(),
            stop: CancellationToken::new(),
        });
        let server = mock.clone();
        tokio::spawn(async move {
            loop {
                let stream = tokio::select! { _ = server.stop.cancelled() => break, value = listener.accept() => value.unwrap().0 };
                let server = server.clone();
                tokio::spawn(async move { if let Err(error) = server.serve(stream).await { eprintln!("synthetic Noise peer: {error}"); } });
            }
        });
        mock
    }
    fn vault(&self, binding: Uuid, token: char) -> Vault {
        let private = [7;32]; let mobile = cloud_crypto::public_key(&private).unwrap();
        let desktop = cloud_crypto::public_key(&[9;32]).unwrap();
        let preview = cloud_crypto::public_key(&[5;32]).unwrap(); let desktop_preview = cloud_crypto::public_key(&[4;32]).unwrap();
        let safety = cloud_crypto::pairing_safety_code(&self.origin,self.gateway,binding,&private,&desktop,&desktop,&mobile,&desktop_preview,&preview).unwrap();
        let connection = RelayConnection { origin:self.origin.clone(),account_id:self.account.clone(),gateway_id:self.gateway.to_string(),binding_id:binding.to_string(),desktop_public_key:STANDARD.encode(desktop) };
        let device_token = token.to_string().repeat(43);
        let account = json!({"origin":self.origin,"account_id":self.account,"login":"synthetic","access_token":"a".repeat(43),"refresh_token":"r".repeat(43),
            "access_deadline":std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs()+3600,
            "installation_id":self.installation,"control_private":STANDARD.encode(private),"device_token":device_token}).to_string();
        let saved = json!({"connection":connection,"installation_id":self.installation,"device_token":device_token,"control_private":STANDARD.encode(private),
            "control_public":STANDARD.encode(mobile),"preview_private":STANDARD.encode([5;32]),"preview_public":STANDARD.encode(preview),
            "desktop_preview_public":STANDARD.encode(desktop_preview),"device_name":"Synthetic","pairing_code":safety}).to_string();
        Vault { origin:self.origin.clone(),account:self.account.clone(),credentials:account,bindings:BTreeMap::from([(binding.to_string(),(connection,saved))]),..Default::default() }
    }
    async fn serve(self: Arc<Self>, mut stream: TcpStream) -> Result<()> {
        let mut header = [0; 8192];
        let length = loop {
            let length = stream.peek(&mut header).await?;
            if header[..length].windows(4).any(|value| value == b"\r\n\r\n") { break length; }
            tokio::time::sleep(std::time::Duration::from_millis(1)).await;
        };
        let headers = std::str::from_utf8(&header[..length])?;
        let path = headers.split_whitespace().nth(1).unwrap();
        if path == "/v1/ws/mobile" {
            let mut socket = tokio_tungstenite::accept_hdr_async(stream, |request: &Request, mut response: Response| {
                assert_eq!(request.headers()["Sec-WebSocket-Protocol"], "bridge-control-v1");
                response.headers_mut().insert("Sec-WebSocket-Protocol", "bridge-control-v1".parse().unwrap());
                Ok(response)
            }).await?;
            tokio::select! { _ = self.stop.cancelled() => {}, _ = socket.next() => {} }
            return Ok(());
        }
        if path != "/bridge-vnt" {
            let current = self.current.lock().unwrap().unwrap();
            let desktop = STANDARD.encode(cloud_crypto::public_key(&[9;32])?);
            if path == format!("/v1/notifications/{current}/events") {
                stream.write_all(b"HTTP/1.1 200 Synthetic\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: changed\n\n").await?;
                loop {
                    tokio::select! { _ = self.stop.cancelled() => return Ok(()), _ = self.notice_changed.notified() => {} }
                    stream.write_all(b"data: changed\n\n").await?;
                }
            }
            if path == format!("/v1/notifications/{current}/snapshot")
                || path == format!("/v1/notifications/{current}/read")
            {
                let read = path.ends_with("/read");
                if !read && self.notice_snapshot_stall.swap(false, Ordering::SeqCst) {
                    self.notice_snapshot_seen.notify_one();
                    tokio::select! { _ = self.stop.cancelled() => return Ok(()), _ = self.notice_snapshot_release.notified() => {} }
                }
                let header_size = headers.find("\r\n\r\n").unwrap() + 4;
                let size = headers
                    .lines()
                    .find_map(|line| {
                        line.split_once(": ")
                            .filter(|(name, _)| name.eq_ignore_ascii_case("content-length"))
                            .and_then(|(_, size)| size.parse::<usize>().ok())
                    })
                    .unwrap();
                let mut consumed = vec![0; header_size + size];
                stream.read_exact(&mut consumed).await?;
                let body: Value = serde_json::from_slice(&consumed[header_size..])?;
                assert_eq!(body.get("ciphertext").is_some(), read);
                assert!(body.get("through").is_none());
                let request = bridge_vnt::notice::Request {
                    origin: &self.origin,
                    binding: current,
                    id: body["request_id"].as_str().unwrap().parse()?,
                    private: &[9; 32],
                    remote: &cloud_crypto::public_key(&[7; 32])?,
                };
                let payload = json!({"enabled":true,"streamId":"synthetic","cursor":1,"events":[],"clients":[]});
                let value =
                    json!({"ciphertext": request.seal_fixture_reply(&payload, read)?}).to_string();
                stream.write_all(format!("HTTP/1.1 200 Synthetic\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{value}",value.len()).as_bytes()).await?;
                return Ok(());
            }
            let value = match path {
                "/v1/capabilities" => json!({"transport":{"protocol":"vnt-v1","control":"bridge-control-v1"},"control_noise":"Noise_KK_25519_ChaChaPoly_BLAKE2s", "preview_noise":"Noise_K_25519_ChaChaPoly_BLAKE2s", "device_discovery":"account_directory_v2", "pairing_method":"desktop_qr_v1"}),
                "/v1/mobile/bindings" => json!({"access":{"version":1,"origin":self.origin,"account_id":self.account,"device_id":self.installation},
                    "bindings":[{"id":current,"gateway_id":self.gateway,"installation_id":self.installation,"gateway_name":"Synthetic","gateway_public_key":desktop,"gateway_online":self.online.load(Ordering::SeqCst),
                        "mobile_public_key":STANDARD.encode(cloud_crypto::public_key(&[7;32])?),"status":"active","access_revision":1,"access_allowed":true}],
                    "gateways":[{"id":self.gateway,"name":"Synthetic","control_public_key":desktop,"online":self.online.load(Ordering::SeqCst)}]}),
                path if path == format!("/v1/bindings/{current}") => json!({"id":current,"gateway_id":self.gateway,"installation_id":self.installation,
                    "gateway_public_key":desktop,"mobile_public_key":STANDARD.encode(cloud_crypto::public_key(&[7;32])?),"status":"active","gateway_online":true}),
                path if path == format!("/v1/transport/mobile/{current}") => {
                    let group = current.simple().to_string();
                    BUSINESS.lock().unwrap().insert(group.clone(), self.origin.trim_start_matches("http://").into());
                    let credential = headers.lines().find_map(|line| line.split_once(": ").filter(|(name,_)| name.eq_ignore_ascii_case("authorization")).map(|(_,value)| value.trim_start_matches("Bearer "))).unwrap();
                    json!({"protocol":"vnt-v1", "origin":self.origin,"account_id":self.account,"device_id":self.installation,"binding":{"id":current},
                        "settings":{"scope_id":current,"generation":1,"role":"mobile","node":"002","peer":"001","group":group,"secret":"s".repeat(43),
                            "server":format!("wss://{}/v1/transport/connect",self.origin.trim_start_matches("http://")),"credential":credential,"service":"bridge.mobile.v1"}})
                },
                "/v1/auth/logout" => json!({}),
                _ => bail!("unexpected synthetic API request {path}"),
            }.to_string();
            let mut consumed=vec![0;length];stream.read_exact(&mut consumed).await?;
            let status=if self.directory_available.load(Ordering::SeqCst) {200} else {503};
            stream.write_all(format!("HTTP/1.1 {status} Synthetic\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{value}",value.len()).as_bytes()).await?;
            return Ok(());
        }
        let mut socket = tokio_tungstenite::accept_hdr_async(stream, |request: &Request, mut response: Response| {
            assert_eq!(request.headers()["Sec-WebSocket-Protocol"], "bridge-noise-v1");
            response.headers_mut().insert("Sec-WebSocket-Protocol", "bridge-noise-v1".parse().unwrap());
            Ok(response)
        }).await?;
        let binding = self.current.lock().unwrap().unwrap(); let channel = Uuid::new_v4(); let canceled = CancellationToken::new();
        self.accepts.fetch_add(1,Ordering::SeqCst);
        // Detect accidental duplicate business connections for the same scope.
        if let Some((_, prior)) = self.active.lock().unwrap().insert(binding,(channel,canceled.clone())) { self.replaced.fetch_add(1,Ordering::SeqCst); prior.cancel(); }
        let result = tokio::select! { _ = canceled.cancelled() => Ok(()), _ = self.stop.cancelled() => Ok(()), result = self.peer(&mut socket,binding,channel) => result };
        let _ = socket.close(None).await;
        let mut active = self.active.lock().unwrap();
        if active.get(&binding).is_some_and(|(id,_)|*id==channel) { active.remove(&binding); }
        result
    }
    async fn peer(&self, socket: &mut Socket, binding: Uuid, channel: Uuid) -> Result<()> {
        use cloud_crypto::{ControlCipher, Frame};
        let private=[9;32];let desktop=cloud_crypto::public_key(&private)?;let mobile=cloud_crypto::public_key(&[7;32])?;
        socket.send(Message::Binary(Frame{kind:1,binding,channel,payload:desktop.to_vec()}.encode()?.into())).await?;
        let prologue=cloud_crypto::control_prologue(&self.origin,self.gateway,binding,channel,&desktop,&mobile)?;
        let mut handshake=cloud_crypto::handshake(&private,&mobile,&prologue,false)?;
        cloud_crypto::handshake_read(&mut handshake,&read(socket).await?.payload)?;
        socket.send(Message::Binary(Frame{kind:2,binding,channel,payload:cloud_crypto::handshake_write(&mut handshake)?}.encode()?.into())).await?;
        let mut cipher=ControlCipher::new(handshake)?;
        control(socket,&mut cipher,binding,channel,json!({"kind":"ready"})).await?;
        ensure!(receive(socket,&mut cipher).await?==json!({"kind":"key_confirm"}),"key confirmation");
        control(socket,&mut cipher,binding,channel,json!({"kind":"key_confirmed"})).await?;
        ensure!(receive(socket,&mut cipher).await?["kind"]=="authorize","existing binding authorization");
        control(socket,&mut cipher,binding,channel,json!({"kind":"authorized","desktop_preview_public_key":STANDARD.encode(cloud_crypto::public_key(&[4;32])?)})).await?;
        let mut requests=BTreeMap::<u64,String>::new();let mut subscriptions=std::collections::BTreeSet::new();
        loop {
            let frame=read(socket).await?;let raw=cipher.decrypt(&frame.payload)?;
            if raw.first()!=Some(&0) {continue;}
            let value:Value=serde_json::from_slice(&raw[1..])?;
            let stream=value["stream_id"].as_u64().unwrap_or(0);
            match value["kind"].as_str().unwrap_or("") {
                "request"=>{ requests.insert(stream,value["path"].as_str().unwrap().into());control(socket,&mut cipher,binding,channel,json!({"kind":"credit","stream_id":stream,"count":4})).await?; }
                "request_end"=>{
                    let path=requests.remove(&stream).unwrap();let sse=path=="/api/updates";
                    if path=="/api/sessions/stalled/sync?mode=recent" { continue; }
                    if path=="/api/send" { self.writes.fetch_add(1,Ordering::SeqCst);self.write_seen.notify_one();continue; }
                    let body=if sse {b"data: changed\n\n".to_vec()} else {json!({"path":path,"authenticated":true,"enabled":true,"streamId":"synthetic","cursor":1,"events":[],"clients":[]}).to_string().into_bytes()};
                    control(socket,&mut cipher,binding,channel,json!({"kind":"response_start","stream_id":stream,"status":200,"headers":{"Content-Type":if sse {"text/event-stream"} else {"application/json"}}})).await?;
                    data(socket,&mut cipher,binding,channel,stream,body).await?;
                    if sse { subscriptions.insert(stream); } else {
                        control(socket,&mut cipher,binding,channel,json!({"kind":"response_end","stream_id":stream})).await?;
                        for id in &subscriptions {data(socket,&mut cipher,binding,channel,*id,b"data: changed\n\n".to_vec()).await?;}
                    }
                }
                "cancel"=>{subscriptions.remove(&stream);}
                "ping"=>{self.ping_seen.notify_one();control(socket,&mut cipher,binding,channel,json!({"kind":"pong","stream_id":0,"id":value["id"]})).await?;}
                _=>{}
            }
        }
    }
    fn stop(&self) {self.stop.cancel();}
}
async fn read(socket:&mut Socket)->Result<cloud_crypto::Frame>{
    let frame=tokio::time::timeout(std::time::Duration::from_secs(25),socket.next()).await?.context("socket closed")??;
    Ok(cloud_crypto::Frame::decode(&frame.into_data())?)
}
async fn receive(socket:&mut Socket,cipher:&mut cloud_crypto::ControlCipher)->Result<Value>{let raw=cipher.decrypt(&read(socket).await?.payload)?;ensure!(raw.first()==Some(&0),"control type");Ok(serde_json::from_slice(&raw[1..])?)}
async fn control(socket:&mut Socket,cipher:&mut cloud_crypto::ControlCipher,binding:Uuid,channel:Uuid,value:Value)->Result<()>{let mut raw=vec![0];raw.extend(serde_json::to_vec(&value)?);send(socket,cipher,binding,channel,raw).await}
async fn data(socket:&mut Socket,cipher:&mut cloud_crypto::ControlCipher,binding:Uuid,channel:Uuid,stream:u64,body:Vec<u8>)->Result<()>{let mut raw=vec![1];raw.extend(stream.to_be_bytes());raw.extend(body);send(socket,cipher,binding,channel,raw).await}
async fn send(socket:&mut Socket,cipher:&mut cloud_crypto::ControlCipher,binding:Uuid,channel:Uuid,raw:Vec<u8>)->Result<()>{socket.send(Message::Binary(cloud_crypto::Frame{kind:2,binding,channel,payload:cipher.encrypt(&raw)?}.encode()?.into())).await?;Ok(())}
fn store(profile:&str,vault:Vault)->Profiles{Profiles{profiles:BTreeMap::from([(profile.into(),vault)]),..Default::default()}}
async fn call(op:&str,profile:&str,binding:Uuid,vault:Vault,root:&str)->Value{action(json!({"op":op,"profile":profile,"binding":binding.to_string(),"stateRoot":root}),store(profile,vault),|_|panic!("no fixture credential write expected")).await.unwrap()}
async fn get(client:&reqwest::Client,entry:&Value,path:&str)->reqwest::Response{let base=entry["entry"].as_str().unwrap().split('#').next().unwrap();client.get(format!("{}{path}",base.trim_end_matches('/'))).header("X-CMB-Cloud-View",entry["authority"].as_str().unwrap()).send().await.unwrap()}

#[tokio::test]
async fn notifications_use_https_without_opening_a_business_transport() {
    let _scope = web::fixture_scope().lock().await;
    crate::diagnostics::enable(true);
    let probe_authorizations = || {
        serde_json::from_str::<Value>(&crate::diagnostics::snapshot())
            .unwrap()
            .as_array()
            .unwrap()
            .iter()
            .filter(|event| event["stage"] == "vnt.probe" && event["state"] == "authorized")
            .count()
    };
    let upstream = MockRelay::start().await;
    let binding = Uuid::new_v4();
    let profile = "coexistence-fixture";
    *upstream.current.lock().unwrap() = Some(binding);
    let root = fixture_root().join(format!("coexistence-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&root).unwrap();
    let root = root.to_str().unwrap();
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let sources = call(
        "notificationSources",
        profile,
        binding,
        upstream.vault(binding, 'd'),
        root,
    )
    .await;
    let notice = &sources["sources"][0];
    let mut events = get(&client, notice, "/api/updates").await.bytes_stream();
    assert_eq!(events.next().await.unwrap().unwrap(), "data: changed\n\n");
    let auth: Value = get(&client, notice, "/api/auth")
        .await
        .json()
        .await
        .unwrap();
    assert_eq!(auth["authenticated"], true);
    assert_eq!(
        get(&client, notice, "/api/mobile/events").await.status(),
        200
    );
    let notice_url = notice["entry"].as_str().unwrap().split('#').next().unwrap();
    let mark = client
        .post(format!("{notice_url}api/mobile/events/read"))
        .header("X-CMB-Cloud-View", notice["authority"].as_str().unwrap())
        .header("X-CSRF-Token", auth["csrf"].as_str().unwrap())
        .json(&json!({"streamId":"synthetic","through":1,"provider":"all"}));
    assert_eq!(mark.send().await.unwrap().status(), 200);
    assert_eq!(
        upstream.accepts.load(Ordering::SeqCst),
        0,
        "Notification requests and subscriptions never open VNT"
    );
    let authorized_before = probe_authorizations();
    let workbench = call("open", profile, binding, upstream.vault(binding, 'd'), root).await;
    let warmup = get(&client, &workbench, "/api/sessions").await;
    assert_eq!(warmup.status(), 200);
    warmup.bytes().await.unwrap();
    assert_eq!(
        probe_authorizations(),
        authorized_before,
        "Opening the relay must not start P2P before the workbench authenticates"
    );
    let workbench_auth = get(&client, &workbench, "/api/auth").await;
    assert_eq!(workbench_auth.status(), 200);
    assert_eq!(
        workbench_auth.json::<Value>().await.unwrap()["authenticated"],
        true
    );
    get(&client, &workbench, "/api/auth").await.bytes().await.unwrap();
    assert_eq!(
        probe_authorizations(),
        authorized_before + 1,
        "P2P may start only after the successful workbench auth body arrives"
    );
    assert_eq!(
        get(&client, notice, "/api/sessions").await.status(),
        403,
        "The notification grant cannot access business data"
    );
    assert_eq!(
        get(&client, &workbench, "/api/sessions").await.status(),
        200
    );
    let workbench_url = workbench["entry"]
        .as_str()
        .unwrap()
        .split('#')
        .next()
        .unwrap();
    assert_eq!(
        client
            .get(format!("{workbench_url}api/auth"))
            .header("X-CMB-Cloud-View", notice["authority"].as_str().unwrap())
            .send()
            .await
            .unwrap()
            .status(),
        403,
        "The notification grant cannot authorize a workbench listener"
    );
    assert_eq!(
        upstream.accepts.load(Ordering::SeqCst),
        1,
        "Only the workbench opens a business connection"
    );
    upstream.notice_changed.notify_one();
    assert_eq!(
        events.next().await.unwrap().unwrap(),
        "data: changed\n\n",
        "The original notification subscription must survive opening the workbench"
    );
    web::close().await;
    assert_eq!(get(&client,notice,"/api/mobile/events").await.status(),200);
    assert_eq!(upstream.accepts.load(Ordering::SeqCst),1,"Returning home cannot redial the notification binding");
    assert_eq!(upstream.replaced.load(Ordering::SeqCst),0,"Neither consumer replaces the other upstream socket");
    web::close_profile(profile).await;upstream.stop();
    crate::diagnostics::enable(false);
}

fn source(values:&Value,profile:&str)->Value { values["sources"].as_array().unwrap().iter().find(|value|value["profile"]==profile).unwrap().clone() }
async fn snapshot(profiles:&BTreeMap<String,Vault>,active:bool)->Value {
    action(json!({"op":"notificationSources","active":active}),Profiles{profiles:profiles.clone(),..Default::default()},|_|panic!("unexpected fixture credential write")).await.unwrap()
}
async fn gone(client:&reqwest::Client,entry:&Value)->bool {
    let base=entry["entry"].as_str().unwrap().split('#').next().unwrap();
    client.get(format!("{base}api/auth")).header("X-CMB-Cloud-View",entry["authority"].as_str().unwrap()).send().await.is_err()
}

#[tokio::test]
async fn shared_binding_scopes_replace_credentials_pairing_and_logout_without_crossing_profiles() {
    let _scope = web::fixture_scope().lock().await;
    let first = MockRelay::start().await;
    let second = MockRelay::start().await;
    let binding = Uuid::new_v4();
    let other = Uuid::new_v4();
    *first.current.lock().unwrap() = Some(binding);
    *second.current.lock().unwrap() = Some(other);
    let profile = "scope-fixture-a";
    let other_profile = "scope-fixture-b";
    let mut profiles = BTreeMap::from([
        (profile.into(), first.vault(binding, 'd')),
        (other_profile.into(), second.vault(other, 'd')),
    ]);
    let root = fixture_root().join(format!("scopes-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&root).unwrap();
    let root = root.to_str().unwrap();
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let initial = snapshot(&profiles, true).await;
    let initial_a = source(&initial, profile);
    let initial_b = source(&initial, other_profile);
    assert_eq!(
        get(&client, &initial_a, "/api/mobile/events")
            .await
            .status(),
        200
    );
    assert_eq!(
        get(&client, &initial_b, "/api/mobile/events")
            .await
            .status(),
        200
    );
    let view = call("open", profile, binding, profiles[profile].clone(), root).await;
    let (a, b) = tokio::join!(
        get(&client, &view, "/api/auth"),
        get(&client, &initial_a, "/api/mobile/events")
    );
    assert_eq!((a.status().as_u16(), b.status().as_u16()), (200, 200));
    assert_eq!(
        first.accepts.load(Ordering::SeqCst),
        1,
        "The inbox does not add a business connection"
    );

    snapshot(&profiles,false).await;
    assert!(gone(&client,&initial_a).await&&gone(&client,&initial_b).await,"Disabling notifications revokes their grants");
    assert_eq!(get(&client,&view,"/api/auth").await.status(),200);
    assert_eq!(first.accepts.load(Ordering::SeqCst),1,"Disabling notifications cannot stop or redial the workbench");
    let restored=snapshot(&profiles,true).await;let restored_a=source(&restored,profile);let restored_b=source(&restored,other_profile);
    assert_eq!(get(&client,&restored_b,"/api/mobile/events").await.status(),200);
    let other_accepts=second.accepts.load(Ordering::SeqCst);

    first.directory_available.store(false,Ordering::SeqCst);
    let unavailable=snapshot(&profiles,true).await;
    assert_eq!(unavailable["errors"].as_array().unwrap().len(),1);
    assert_eq!(get(&client,&view,"/api/auth").await.status(),200,"A directory outage is not revocation of the active workbench");
    assert_eq!(first.accepts.load(Ordering::SeqCst),1);
    first.directory_available.store(true,Ordering::SeqCst);first.online.store(false,Ordering::SeqCst);
    let offline=snapshot(&profiles,true).await;
    assert_eq!(source(&offline,profile)["binding"],binding.to_string(),"An offline computer retains its approved notification source");
    first.online.store(true,Ordering::SeqCst);

    profiles.insert(profile.into(), first.vault(binding, 'e'));
    let renewed = snapshot(&profiles, true).await;
    let renewed_a = source(&renewed, profile);
    let renewed_b = source(&renewed, other_profile);
    assert!(
        gone(&client, &view).await && gone(&client, &restored_a).await,
        "Credential replacement invalidates previous grants"
    );
    assert_eq!(
        get(&client, &renewed_a, "/api/mobile/events")
            .await
            .status(),
        200
    );
    assert_eq!(
        get(&client, &renewed_b, "/api/mobile/events")
            .await
            .status(),
        200
    );
    assert_eq!(
        second.accepts.load(Ordering::SeqCst),
        other_accepts,
        "Another profile does not reconnect during credential replacement"
    );
    let renewed_view = call("open", profile, binding, profiles[profile].clone(), root).await;
    assert_eq!(get(&client, &renewed_view, "/api/auth").await.status(), 200);
    assert_eq!(
        first.accepts.load(Ordering::SeqCst),
        2,
        "Only opening the renewed workbench starts a business connection"
    );

    let paired=Uuid::new_v4();*first.current.lock().unwrap()=Some(paired);
    let mut repaired=first.vault(paired,'e');repaired.bindings.extend(profiles[profile].bindings.clone());profiles.insert(profile.into(),repaired);
    let repaired=snapshot(&profiles,true).await;let repaired_a=source(&repaired,profile);
    assert_eq!(repaired["sources"].as_array().unwrap().iter().filter(|value|value["profile"]==profile).count(),1,"Old locally retained pairing proofs do not duplicate the source");
    assert_eq!(repaired_a["binding"],paired.to_string());
    assert_eq!(repaired_a["archiveOrigin"],initial_a["archiveOrigin"],"Re-pairing retains stable archive identity");
    assert!(gone(&client,&renewed_view).await&&gone(&client,&renewed_a).await,"Re-pairing retires the old binding scopes");
    assert_eq!(get(&client,&repaired_a,"/api/mobile/events").await.status(),200);
    let repaired_view=call("open",profile,paired,profiles[profile].clone(),root).await;
    assert_eq!(get(&client,&repaired_view,"/api/auth").await.status(),200);
    assert_eq!(first.accepts.load(Ordering::SeqCst),3);
    action(json!({"op":"logout","profile":profile}),Profiles{profiles:profiles.clone(),..Default::default()},|_|Ok(())).await.unwrap();
    assert!(gone(&client,&repaired_view).await&&gone(&client,&repaired_a).await,"Logout closes all scopes of that profile");
    assert_eq!(get(&client,&renewed_b,"/api/mobile/events").await.status(),200);
    assert_eq!(second.accepts.load(Ordering::SeqCst),other_accepts,"Logout does not interrupt a different profile");
    web::close_profile(other_profile).await;first.stop();second.stop();
}

#[tokio::test]
async fn reopen_same_binding_reuses_business_session_and_view() {
    let _scope = web::fixture_scope().lock().await;
    let upstream = MockRelay::start().await;
    let binding = Uuid::new_v4();
    let profile = "diagnostic-reopen-fixture";
    *upstream.current.lock().unwrap() = Some(binding);
    let root = fixture_root().join(format!("reopen-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&root).unwrap();
    let root = root.to_str().unwrap();
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let first = call("open", profile, binding, upstream.vault(binding, 'd'), root).await;
    assert_eq!(get(&client, &first, "/api/auth").await.status(), 200);
    let first_count=upstream.accepts.load(Ordering::SeqCst);
    let second = call("open", profile, binding, upstream.vault(binding, 'd'), root).await;
    assert_eq!(get(&client, &second, "/api/auth").await.status(), 200);
    let second_count=upstream.accepts.load(Ordering::SeqCst);
    assert_eq!(first["entry"], second["entry"]);
    assert_eq!(first["archiveOrigin"], second["archiveOrigin"]);
    web::close_profile(profile).await;
    upstream.stop();
    assert_eq!(second_count,first_count,"Reopening the same active cloud binding unnecessarily redialed its business session");
}


#[tokio::test]
async fn stalled_transcript_checks_the_same_socket_without_interrupting_a_write() {
    let _scope = web::fixture_scope().lock().await;
    let upstream = MockRelay::start().await;
    let binding = Uuid::new_v4();
    let profile = "quiet-transcript";
    *upstream.current.lock().unwrap() = Some(binding);
    let root = fixture_root().join(format!("stalled-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&root).unwrap();
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let view = call("open", profile, binding, upstream.vault(binding, 'd'), root.to_str().unwrap()).await;
    assert_eq!(get(&client, &view, "/api/auth").await.status(), 200);
    let base = view["entry"].as_str().unwrap().split('#').next().unwrap();
    let write = client.post(format!("{base}api/send")).header("X-CMB-Cloud-View", view["authority"].as_str().unwrap()).json(&json!({"text":"fixture"}));
    let pending = tokio::spawn(async move { write.send().await.unwrap() });
    let seconds = std::time::Duration::from_secs;
    tokio::time::timeout(seconds(3), upstream.write_seen.notified()).await.unwrap();
    let read = get(&client, &view, "/api/sessions/stalled/sync?mode=recent");
    tokio::select! {
        _ = read => panic!("no transcript was provided"),
        signal = tokio::time::timeout(seconds(7), upstream.ping_seen.notified()) => signal.expect("no early proof"),
    }
    assert_eq!(get(&client, &view, "/api/auth").await.status(), 200);
    assert_eq!(upstream.accepts.load(Ordering::SeqCst), 1);
    assert_eq!(upstream.writes.load(Ordering::SeqCst), 1);
    assert!(!pending.is_finished());
    web::network_changed().await;
    assert_eq!(tokio::time::timeout(seconds(3), pending).await.unwrap().unwrap().status(), 503);
    web::close().await;
    web::close_profile(profile).await;
    upstream.stop();
}

#[tokio::test]
async fn network_change_keeps_view_and_notifications_but_replaces_business_socket() {
    let _scope = web::fixture_scope().lock().await;
    let upstream = MockRelay::start().await;
    let binding = Uuid::new_v4();
    let profile = "network-change-fixture";
    *upstream.current.lock().unwrap() = Some(binding);
    let root = fixture_root().join(format!("network-change-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&root).unwrap();
    let root = root.to_str().unwrap();
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let sources = call("notificationSources", profile, binding, upstream.vault(binding, 'd'), root).await;
    let notice = source(&sources, profile);
    let view = call("open", profile, binding, upstream.vault(binding, 'd'), root).await;
    assert_eq!(get(&client, &view, "/api/auth").await.status(), 200);
    assert_eq!(upstream.accepts.load(Ordering::SeqCst), 1);
    let base=view["entry"].as_str().unwrap().split('#').next().unwrap();
    let write=client.post(format!("{base}api/send")).header("X-CMB-Cloud-View",view["authority"].as_str().unwrap()).json(&json!({"text":"synthetic"}));
    let pending=tokio::spawn(async move { write.send().await.unwrap() });
    tokio::time::timeout(std::time::Duration::from_secs(3),upstream.write_seen.notified()).await.unwrap();
    // Both handover directions keep the exact page grant and the notice source.
    for expected in 2..=3 {
        web::network_changed().await;
        let response = tokio::time::timeout(std::time::Duration::from_secs(3), get(&client, &view, "/api/auth")).await.unwrap();
        assert_eq!(response.status(), 200);
        assert_eq!(get(&client, &notice, "/api/mobile/events").await.status(), 200);
        assert_eq!(upstream.accepts.load(Ordering::SeqCst), expected);
        let same = call("open", profile, binding, upstream.vault(binding, 'd'), root).await;
        assert_eq!(same["entry"], view["entry"]);
        assert_eq!(same["archiveOrigin"], view["archiveOrigin"]);
    }
    assert_eq!(tokio::time::timeout(std::time::Duration::from_secs(3),pending).await.unwrap().unwrap().status(),503);
    assert_eq!(upstream.writes.load(Ordering::SeqCst),1,"A write whose reply was lost must never be replayed");
    web::close().await;
    web::network_changed().await;
    assert_eq!(get(&client, &notice, "/api/mobile/events").await.status(), 200);
    assert_eq!(upstream.accepts.load(Ordering::SeqCst), 3, "Notification-only handover cannot start VNT");
    web::close_profile(profile).await;
    upstream.stop();
}


#[tokio::test]
async fn network_change_terminates_old_https_notification_stream_without_starting_vnt() {
    let _scope = web::fixture_scope().lock().await;
    let upstream = MockRelay::start().await;
    let binding = Uuid::new_v4();
    *upstream.current.lock().unwrap() = Some(binding);
    let profile = "notice-handover-fixture";
    let root = fixture_root().join(format!("notice-handover-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&root).unwrap();
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let sources = call("notificationSources", profile, binding, upstream.vault(binding, 'd'), root.to_str().unwrap()).await;
    let notice = source(&sources, profile);
    let mut stream = get(&client, &notice, "/api/updates").await.bytes_stream();
    assert!(stream.next().await.unwrap().is_ok());
    web::network_changed().await;
    let ended = tokio::time::timeout(std::time::Duration::from_millis(500), stream.next()).await;
    web::close_profile(profile).await;
    upstream.stop();
    assert!(ended.is_ok(), "The old HTTPS stream survives handover until its network timeout");
    assert_eq!(upstream.accepts.load(Ordering::SeqCst), 0, "Notification recovery cannot start VNT");
}


#[tokio::test]
async fn repeated_handover_cancels_stalled_notice_snapshot_and_retains_source() {
    let _scope = web::fixture_scope().lock().await;
    let upstream = MockRelay::start().await;
    let binding = Uuid::new_v4();
    *upstream.current.lock().unwrap() = Some(binding);
    let profile = "stalled-notice-handover-fixture";
    let root = fixture_root().join(format!("notice-stall-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&root).unwrap();
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let sources = call("notificationSources", profile, binding, upstream.vault(binding, 'd'), root.to_str().unwrap()).await;
    let notice = source(&sources, profile);
    for _ in 0..3 {
        upstream.notice_snapshot_stall.store(true, Ordering::SeqCst);
        let next_client=client.clone(); let next_notice=notice.clone();
        let pending=tokio::spawn(async move {get(&next_client,&next_notice,"/api/mobile/events").await});
        tokio::time::timeout(std::time::Duration::from_secs(2),upstream.notice_snapshot_seen.notified()).await.unwrap();
        web::network_changed().await;
        let result=tokio::time::timeout(std::time::Duration::from_millis(500),pending).await;
        upstream.notice_snapshot_release.notify_one();
        assert_eq!(result.expect("Old snapshot survived a network reset").unwrap().status(),503);
        let fresh=tokio::time::timeout(std::time::Duration::from_secs(2),get(&client,&notice,"/api/mobile/events")).await.unwrap();
        assert_eq!(fresh.status(),200,"Existing notification grant must survive handover");
    }
    assert_eq!(upstream.accepts.load(Ordering::SeqCst),0,"Notification recovery cannot start VNT");
    web::close_profile(profile).await;
    upstream.stop();
}

#[tokio::test]
async fn queued_reads_cannot_take_the_last_slot_from_a_message() {
    use std::time::Duration;
    let _scope = web::fixture_scope().lock().await;
    let upstream = MockRelay::start().await;
    let binding = Uuid::new_v4();
    *upstream.current.lock().unwrap() = Some(binding);
    let profile = "read-capacity-fixture";
    let dir = fixture_root().join(format!("capacity-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let view = call("open", profile, binding, upstream.vault(binding, 'd'), dir.to_str().unwrap()).await;
    let base = view["entry"].as_str().unwrap().split('#').next().unwrap();
    // The GET notification route has a separate transport. Exercise real
    // workbench subscriptions on the same session that carries the send.
    let subscribe = || client.post(format!("{base}api/updates"))
        .header("X-CMB-Cloud-View", view["authority"].as_str().unwrap())
        .json(&json!({"specs":[{"kind":"clients"}]})).send();
    let mut readers = vec![];
    for _ in 0..7 {
        let response = subscribe().await.unwrap();
        assert_eq!(response.status(), 200);
        readers.push(response);
    }
    let next = subscribe();
    tokio::pin!(next);
    assert!(tokio::time::timeout(Duration::from_millis(150), &mut next).await.is_err());
    let post = client.post(format!("{base}api/send"))
        .header("X-CMB-Cloud-View", view["authority"].as_str().unwrap())
        .json(&json!({"text":"synthetic"}));
    let pending = tokio::spawn(async move { post.send().await.unwrap() });
    tokio::time::timeout(Duration::from_secs(3), upstream.write_seen.notified()).await.unwrap();
    assert_eq!(upstream.accepts.load(Ordering::SeqCst), 1);
    web::network_changed().await;
    assert_eq!(pending.await.unwrap().status(), 503);
    assert_eq!(next.await.unwrap().status(), 503);
    assert_eq!(upstream.writes.load(Ordering::SeqCst), 1);
    web::close_profile(profile).await;
    upstream.stop();
}
