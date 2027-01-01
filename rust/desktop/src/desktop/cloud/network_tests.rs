use super::*;
use anyhow::Context;
use bridge_storage::Directory;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream},
    sync::oneshot,
};
use tokio_rustls::{
    TlsAcceptor,
    rustls::{
        ServerConfig,
        pki_types::{CertificateDer, PrivatePkcs8KeyDer},
    },
};
use uuid::Uuid;

struct Server {
    origin: String,
    account: Uuid,
    client: Client,
    calls: Mutex<Vec<String>>,
    devices: Mutex<BTreeMap<Uuid, String>>,
    enrollments: AtomicUsize,
    lose_enrollment: AtomicBool,
    stop: Mutex<Option<oneshot::Sender<()>>>,
}
impl Drop for Server {
    fn drop(&mut self) {
        if let Ok(slot) = self.stop.get_mut()
            && let Some(stop) = slot.take()
        {
            let _ = stop.send(());
        }
    }
}
impl Server {
    async fn start() -> Result<Arc<Self>> {
        let cert = rcgen::generate_simple_self_signed(vec!["127.0.0.1".into()])?;
        let config = ServerConfig::builder_with_provider(Arc::new(
            tokio_rustls::rustls::crypto::aws_lc_rs::default_provider(),
        ))
        .with_safe_default_protocol_versions()?
        .with_no_client_auth()
        .with_single_cert(
            vec![CertificateDer::from(cert.cert.der().to_vec())],
            PrivatePkcs8KeyDer::from(cert.signing_key.serialize_der()).into(),
        )?;
        let client = Client::builder()
            .no_proxy()
            .https_only(true)
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .add_root_certificate(reqwest::Certificate::from_der(cert.cert.der())?)
            .timeout(Duration::from_secs(3))
            .build()?;
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let (stop, mut stopped) = oneshot::channel();
        let server = Arc::new(Self {
            origin: format!("https://{}", listener.local_addr()?),
            account: Uuid::new_v4(),
            client,
            calls: Mutex::default(),
            devices: Mutex::default(),
            enrollments: AtomicUsize::new(0),
            lose_enrollment: AtomicBool::new(false),
            stop: Mutex::new(Some(stop)),
        });
        let weak = Arc::downgrade(&server);
        let acceptor = TlsAcceptor::from(Arc::new(config));
        tokio::spawn(async move {
            loop {
                let stream = tokio::select! { _ = &mut stopped => break, next = listener.accept() => match next { Ok((stream,_))=>stream, Err(_)=>break } };
                let Some(server) = weak.upgrade() else { break };
                let acceptor = acceptor.clone();
                tokio::spawn(async move {
                    let _ = server.serve(acceptor, stream).await;
                });
            }
        });
        Ok(server)
    }
    async fn serve(&self, acceptor: TlsAcceptor, stream: TcpStream) -> Result<()> {
        let mut stream = BufReader::new(acceptor.accept(stream).await?);
        let mut first = String::new();
        stream.read_line(&mut first).await?;
        let path = first
            .split_whitespace()
            .nth(1)
            .context("request path missing")?
            .to_owned();
        self.calls.lock().unwrap().push(path.clone());
        let mut length = 0;
        loop {
            let mut line = String::new();
            stream.read_line(&mut line).await?;
            if line == "\r\n" {
                break;
            }
            ensure!(!line.is_empty() && line.len() < 8192);
            if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                length = value.trim().parse::<usize>()?;
            }
        }
        ensure!(length <= 65536);
        let mut bytes = vec![0; length];
        stream.read_exact(&mut bytes).await?;
        let body: Value = if bytes.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&bytes)?
        };
        let response = match path.as_str() {
            "/v1/capabilities" => {
                json!({"web_client":{"enabled":true,"origin":self.origin,"protocol":"bridge-web-proxy-v1"},
                "transport":{"protocol":"vnt-v1","control":"bridge-control-v1","web":true}})
            }
            "/v1/auth/login" => {
                ensure!(body["login"] == "fixture" && body["password"] == "synthetic-password");
                json!({"account":{"id":self.account,"login":"fixture"},"access_token":format!("access-{}", Uuid::new_v4()),
                    "refresh_token":format!("refresh-{}",Uuid::new_v4()),"expires_in":900})
            }
            "/v1/gateways/enroll" => {
                self.enrollments.fetch_add(1, Ordering::AcqRel);
                let id: Uuid = serde_json::from_value(body["id"].clone())?;
                let key = body["control_public_key"]
                    .as_str()
                    .context("public key missing")?;
                {
                    let mut devices = self.devices.lock().unwrap();
                    if let Some(old) = devices.get(&id) {
                        ensure!(old == key, "relogin changed device keys");
                    }
                    devices.insert(id, key.into());
                }
                if self.lose_enrollment.swap(false, Ordering::AcqRel) {
                    return Ok(());
                }
                json!({"id":id,"account_id":self.account,"role":"gateway","control_public_key":key,"device_token":"d".repeat(43)})
            }
            "/v1/auth/logout" => json!({"logged_out":true}),
            "/v1/account/entitlement" => {
                json!({"required":true,"active":true,"server_time":"2027-01-01T00:00:00Z","expires_at":"2099-01-01T00:00:00Z"})
            }
            "/v1/account/redeem" => {
                ensure!(
                    body["request_id"]
                        .as_str()
                        .is_some_and(|value| Uuid::parse_str(value).is_ok())
                );
                json!({"id":Uuid::new_v4(),"days":30,"created_at":"2027-01-01T00:00:00Z","expires_at":"2099-01-01T00:00:00Z"})
            }
            _ => anyhow::bail!("unexpected fixture request"),
        };
        let bytes = serde_json::to_vec(&response)?;
        let mut stream = stream.into_inner();
        stream.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",bytes.len()).as_bytes()).await?;
        stream.write_all(&bytes).await?;
        stream.shutdown().await?;
        Ok(())
    }
}
struct CredentialCleanup(Vec<u16>);
impl Drop for CredentialCleanup {
    fn drop(&mut self) {
        unsafe {
            windows_sys::Win32::Security::Credentials::CredDeleteW(
                self.0.as_ptr(),
                windows_sys::Win32::Security::Credentials::CRED_TYPE_GENERIC,
                0,
            );
        }
    }
}
fn cleanup(root: &Path, origin: &str, account: Uuid) -> Result<CredentialCleanup> {
    let id = hex::encode(Sha256::digest(format!("{origin}\0{account}")));
    let canonical = root.canonicalize()?;
    let path = canonical.to_str().unwrap();
    let path = path.strip_prefix(r"\\?\").unwrap_or(path);
    let digest = hex::encode(Sha256::digest(path.as_bytes()));
    Ok(CredentialCleanup(
        format!(
            "{id}@io.github.try2love.codexmobilebridge.{}.cloud.v1",
            &digest[..24]
        )
        .encode_utf16()
        .chain([0])
        .collect(),
    ))
}

#[tokio::test]
async fn https_account_flow_preserves_device_identity_redeems_once_and_revokes_logout() -> Result<()>
{
    let server = Server::start().await?;
    let root = tempfile::tempdir()?;
    let directory = Directory::open(root.path().join("desktop"))?;
    let data = directory.root().to_owned();
    let _cleanup = cleanup(&data, &server.origin, server.account)?;
    let console = Console::new(directory, root.path().join("codex"))?;
    TEST_CLIENT.scope(server.client.clone(), async {
        let login = json!({"action":"login","dataDir":data,"origin":server.origin,"login":"fixture","password":"synthetic-password"});
        let first = console.action("cloud",login.clone()).await?;
        ensure!(first["configured"] == true && first["enabled"] == true && first["web_access"]["allowed"] == false);
        ensure!(!first.to_string().contains("access_token") && !first.to_string().contains("control_private"));
        let mut again = login; again["profile_id"] = first["profile_id"].clone(); again["connection_generation"] = first["connection_generation"].clone();
        let second = console.action("cloud", again.clone()).await?;
        assert_eq!(first["gateway_id"],second["gateway_id"]);
        assert!(console.action("cloud",again).await.is_err());
        assert_eq!(server.devices.lock().unwrap().len(),1);
        assert_eq!(server.enrollments.load(Ordering::Acquire),2);
        let scoped = |action: &str| json!({"action":action,"dataDir":data,"profile_id":second["profile_id"],"connection_generation":second["connection_generation"]});
        let mut redeem = scoped("redeem"); redeem["code"] = json!("synthetic-code");
        assert_eq!(console.action("cloud",redeem).await?["redeemed"],true);
        let logout = console.action("cloud",scoped("logout")).await?;
        assert_eq!(logout["remote_logout_confirmed"],true);
        assert_eq!(console.action("cloudStatus",json!(data)).await?["profiles"],json!([]));
        assert_eq!(server.calls.lock().unwrap().iter().filter(|path|path.as_str()=="/v1/account/redeem").count(),1);
        assert_eq!(server.calls.lock().unwrap().iter().filter(|path|path.as_str()=="/v1/auth/logout").count(),2);
        Ok::<_,anyhow::Error>(())
    }).await
}

#[tokio::test]
async fn lost_enrollment_receipt_is_never_replayed_and_explicit_login_reuses_reserved_identity()
-> Result<()> {
    let server = Server::start().await?;
    server.lose_enrollment.store(true, Ordering::Release);
    let root = tempfile::tempdir()?;
    let directory = Directory::open(root.path().join("desktop"))?;
    let data = directory.root().to_owned();
    let _cleanup = cleanup(&data, &server.origin, server.account)?;
    let console = Console::new(directory, root.path().join("codex"))?;
    TEST_CLIENT.scope(server.client.clone(),async {
        let login = json!({"action":"login","dataDir":data,"origin":server.origin,"login":"fixture","password":"synthetic-password"});
        assert!(console.action("cloud",login.clone()).await.is_err());
        let waiting = console.action("cloudStatus",json!(data)).await?;
        assert_eq!(waiting["profiles"][0]["enabled"],false);
        assert_eq!(server.enrollments.load(Ordering::Acquire),1);
        let resumed = console.action("cloud",login).await?;
        assert_eq!(resumed["gateway_id"],waiting["profiles"][0]["gateway_id"]);
        assert_eq!(server.devices.lock().unwrap().len(),1);
        assert_eq!(server.enrollments.load(Ordering::Acquire),2);
        Ok::<_,anyhow::Error>(())
    }).await
}
