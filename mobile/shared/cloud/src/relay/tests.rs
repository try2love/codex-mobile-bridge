use super::*;
use std::io::{Read, Write};

#[test]
fn only_interactive_transcripts_advance_transport_probes() {
    for path in ["/api/sessions/t/sync?mode=recent", "/api/desktop-sessions/other/sync?mode=body", "/api/sessions/t/timeline"] {
        assert!(Relay::interactive_read(&Method::GET, path));
        assert!(!Relay::interactive_read(&Method::POST, path));
    }
    for path in ["/api/updates", "/api/sessions/t/sync?mode=watch", "/api/sessions/t/events",
        "/api/sessions/t/sync?mode=recent&wait=12", "/api/sessions/t/detail?waitMs=1000"] {
        assert!(!Relay::interactive_read(&Method::GET, path));
    }
}

#[test]
fn only_complete_bounded_authenticated_objects_authorize_probes() {
    let ok = br#"{"authenticated":true}"#;
    assert!(authenticated_workbench_body(ok));
    for invalid in [r#"{"authenticated":"true"}"#, r#"{"authenticated":false}"#,
                    r#"{"ok":true}"#, r#"{"authenticated":true"#, "not json"] {
        assert!(!authenticated_workbench_body(invalid.as_bytes()));
    }
    let mut oversized = ok.to_vec();
    oversized.resize(MAX_AUTH_RESPONSE + 1, b' ');
    assert!(!authenticated_workbench_body(&oversized));
}

fn account(origin: &str) -> AccountSecrets {
    AccountSecrets {
        origin: origin.into(), account_id: Uuid::new_v4().to_string(), login: "fixture".into(),
        access_token: "a".repeat(43), refresh_token: "r".repeat(43), refresh_request_id: String::new(),
        access_deadline: now() + 3600, installation_id: Uuid::new_v4().to_string(),
        control_private: b64(&[7; 32]), device_token: "d".repeat(43),
    }
}
fn listener() -> (std::net::TcpListener, String) {
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    (listener, origin)
}
fn serve(listener: std::net::TcpListener, replies: Vec<Value>) -> std::thread::JoinHandle<Vec<(String, Value)>> {
    std::thread::spawn(move || replies.into_iter().map(|reply| {
        let (mut stream, _) = listener.accept().unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut header = Vec::new();
        while !header.ends_with(b"\r\n\r\n") {
            let mut byte = [0]; stream.read_exact(&mut byte).unwrap(); header.push(byte[0]);
            assert!(header.len() < 8192);
        }
        let header = String::from_utf8(header).unwrap();
        let length = header.lines().find_map(|line| line.to_ascii_lowercase().strip_prefix("content-length: ")
            .and_then(|value| value.parse::<usize>().ok())).unwrap_or(0);
        let mut body = vec![0; length]; stream.read_exact(&mut body).unwrap();
        let text = reply.to_string();
        write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", text.len(), text).unwrap();
        (header.lines().next().unwrap().to_owned(), if body.is_empty() { Value::Null } else { serde_json::from_slice(&body).unwrap() })
    }).collect())
}
fn capabilities_fixture() -> Value {
    json!({"transport":{"protocol":"vnt-v1","control":"bridge-control-v1"}, "control_noise":"Noise_KK_25519_ChaChaPoly_BLAKE2s",
        "preview_noise":"Noise_K_25519_ChaChaPoly_BLAKE2s", "device_discovery":"account_directory_v2", "pairing_method":"desktop_qr_v1"})
}
fn binding(account: &AccountSecrets) -> Value {
    json!({"id":Uuid::new_v4(), "gateway_id":Uuid::new_v4(), "installation_id":account.installation_id,
        "gateway_name":"Desktop", "gateway_public_key":b64(&cloud_crypto::public_key(&[9;32]).unwrap()),
        "gateway_online":true, "mobile_public_key":b64(&cloud_crypto::public_key(&[7;32]).unwrap()),
        "status":"active", "access_revision":1, "access_allowed":false, "replaces_binding_id":null})
}

#[tokio::test]
async fn directory_reads_preserve_unpaired_computers_without_creating_requests() {
        let _network_scope = crate::web::fixture_scope().lock().await;
    let (socket, origin) = listener(); let account = account(&origin); let record = binding(&account);
    let other = json!({"id":Uuid::new_v4(), "name":"Unpaired", "control_public_key":record["gateway_public_key"], "online":true});
    let scope = json!({"version":1, "origin":origin, "account_id":account.account_id, "device_id":account.installation_id});
    let directory = json!({"bindings":[record.clone()], "gateways":[
        {"id":record["gateway_id"],"name":"Desktop","control_public_key":record["gateway_public_key"],"online":true}, other], "access":scope});
    let server = serve(socket, vec![capabilities_fixture(), directory]);
    let rows = devices(&serde_json::to_string(&account).unwrap(), &origin, &account.account_id).await.unwrap();
    assert_eq!(rows.len(), 2); assert_eq!(rows[0].status, CloudDeviceStatus::Active); assert!(!rows[0].access_allowed);
    assert_eq!(rows[1].status, CloudDeviceStatus::Unpaired); assert!(rows[1].binding_id.is_empty());
    let calls = server.join().unwrap();
    assert_eq!(calls.iter().map(|call| call.0.as_str()).collect::<Vec<_>>(), ["GET /v1/capabilities HTTP/1.1", "GET /v1/mobile/bindings HTTP/1.1"]);
}

#[tokio::test]
async fn another_account_cannot_supply_a_directory_for_this_installation() {
        let _network_scope = crate::web::fixture_scope().lock().await;
    let (socket, origin) = listener(); let account = account(&origin);
    let server = serve(socket, vec![capabilities_fixture(), json!({"bindings":[],"gateways":[],"access":
        {"version":1,"origin":origin,"account_id":Uuid::new_v4(),"device_id":account.installation_id}})]);
    assert!(devices(&serde_json::to_string(&account).unwrap(), &origin, &account.account_id).await.is_err());
    server.join().unwrap();
}

#[tokio::test]
async fn explicit_repair_targets_the_exact_previous_binding() {
        let _network_scope = crate::web::fixture_scope().lock().await;
    let (socket, origin) = listener(); let account = account(&origin); let mut record = binding(&account);
    let previous = Uuid::new_v4().to_string(); record["status"] = json!("pending"); record["replaces_binding_id"] = json!(previous);
    let gateway = parse_gateway(&origin, &record["gateway_id"], &record["gateway_name"], &record["gateway_public_key"], true).unwrap();
    let server = serve(socket, vec![record.clone()]);
    let result = request_pairing(&serde_json::to_string(&account).unwrap(), gateway, &account.account_id, Some(previous.clone())).await.unwrap();
    assert_eq!(result.status, CloudDeviceStatus::Pending);
    let calls = server.join().unwrap(); assert_eq!(calls[0].0,"POST /v1/mobile/pair HTTP/1.1");
    assert_eq!(calls[0].1,json!({"gateway_id":record["gateway_id"],"gateway_public_key":record["gateway_public_key"],"replace_binding_id":previous}));
}

#[test]
fn a_qr_requires_the_current_binding_full_fingerprint_and_one_challenge() {
    let (_, origin) = listener(); let account = account(&origin); let record = binding(&account);
    let enrollment = new_binding(parse_gateway(&origin, &record["gateway_id"], &record["gateway_name"], &record["gateway_public_key"], true).unwrap(), record["id"].as_str().unwrap().into(), &serde_json::to_string(&account).unwrap(), "Phone".into()).unwrap();
    let mut secret: BindingSecrets = serde_json::from_str(&enrollment.binding_credentials).unwrap();
    secret.pairing_code = ["ABCDEF12"; 8].join(" "); let nonce="0123456789abcdef0123456789abcdef";
    let payload=format!("bridge-pair:v1:{}:{}:{nonce}",secret.connection.binding_id,secret.pairing_code.replace(' ',""));
    assert_eq!(scan_token(&secret,&payload).unwrap(),nonce);
    for invalid in [payload.replace("ABCDEF12","ABCDEF13"),payload.replace(&secret.connection.binding_id,&Uuid::new_v4().to_string()),format!("{payload}:extra"),payload.replace(nonce,&nonce.to_uppercase())] {
        assert!(scan_token(&secret,&invalid).is_err());
    }
}


#[tokio::test]
async fn network_handover_cancels_stalled_http_without_replaying_and_drops_old_pool() {
    use http_body_util::Full;
    use hyper::{Request, Response, body::Incoming, service::service_fn};
    use hyper_util::rt::TokioIo;
    use std::sync::atomic::{AtomicUsize, Ordering};
    let _scope = crate::web::fixture_scope().lock().await;
    let listener = tokio::net::TcpListener::bind(("127.0.0.1",0)).await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let accepts = Arc::new(AtomicUsize::new(0));
    let writes = Arc::new(AtomicUsize::new(0));
    let received = Arc::new(tokio::sync::Notify::new());
    let stop = CancellationToken::new();
    let shutdown=stop.clone();let count=accepts.clone();let posted=writes.clone();let signal=received.clone();
    let server=tokio::spawn(async move {
        loop {
            let stream=tokio::select! {_=shutdown.cancelled()=>return, next=listener.accept()=>next.unwrap().0};
            count.fetch_add(1,Ordering::SeqCst);
            let posted=posted.clone();let signal=signal.clone();let shutdown=shutdown.clone();
            tokio::spawn(async move {
                let service=service_fn(move |request:Request<Incoming>| {
                    let posted=posted.clone();let signal=signal.clone();
                    async move {
                        if request.uri().path()=="/v1/stall" {
                            posted.fetch_add(1,Ordering::SeqCst);signal.notify_one();
                            return std::future::pending::<std::result::Result<Response<Full<bytes::Bytes>>,std::convert::Infallible>>().await;
                        }
                        Ok(Response::new(Full::new(bytes::Bytes::from_static(b"{\"ok\":true}"))))
                    }
                });
                tokio::select! {_=shutdown.cancelled()=>{}, _=hyper::server::conn::http1::Builder::new().serve_connection(TokioIo::new(stream),service)=>{}}
            });
        }
    });
    for _ in 0..2 { assert_eq!(api(&origin,"/v1/probe",Method::GET,None,"").await.unwrap()["ok"],true); }
    assert_eq!(accepts.load(Ordering::SeqCst),1,"Stable network should reuse the HTTPS client pool");
    let old=origin.clone();
    let stalled=tokio::spawn(async move {api(&old,"/v1/stall",Method::POST,Some(json!({})),"").await});
    tokio::time::timeout(Duration::from_secs(1),received.notified()).await.unwrap();
    reset_api_network();
    assert!(tokio::time::timeout(Duration::from_millis(500),stalled).await.unwrap().unwrap().is_err());
    assert_eq!(api(&origin,"/v1/probe",Method::GET,None,"").await.unwrap()["ok"],true);
    assert_eq!(accepts.load(Ordering::SeqCst),2,"Handover must use a fresh connection");
    assert_eq!(writes.load(Ordering::SeqCst),1,"Unknown POST cannot be replayed");
    stop.cancel();server.await.unwrap();
}
