use super::*;
use anyhow::Context;
use bridge_domain::{
    CanonicalPath, PathFlavor, ThreadProvenance,
    terminal::{Action, Directory as Scope, Info, Reply, State as TerminalState},
};
use bridge_providers::terminals::{InputReceipts, Output};
use tokio::sync::Notify;
mod command;

#[derive(Clone, Default)]
struct TerminalFactory {
    opens: Arc<AtomicUsize>,
    closes: Arc<AtomicUsize>,
    inputs: Arc<AtomicUsize>,
    commands: Arc<AtomicUsize>,
    channels: Arc<AtomicUsize>,
    gate: Arc<Notify>,
    entered: Arc<Notify>,
    blocked: Arc<AtomicBool>,
}
struct Channel {
    factory: TerminalFactory,
    thread: Uuid,
    output: Output,
    receipts: InputReceipts,
    opened: bool,
    closed: bool,
    running: bool,
    scope: Scope,
}
impl Drop for Channel {
    fn drop(&mut self) {
        if !self.closed {
            self.factory.closes.fetch_add(1, Ordering::AcqRel);
        }
    }
}
impl Channel {
    fn info(&self) -> Info {
        Info {
            target: ThreadProvenance {
                thread_id: self.thread,
                source: Source::Cli,
                provider: "openai".into(),
                cwd: CanonicalPath::new("/remote/project", PathFlavor::Posix).unwrap(),
            },
            cwd: if self.scope == Scope::Home {
                "/remote/home"
            } else {
                "/remote/project"
            }
            .into(),
            shell: "/bin/sh".into(),
        }
    }
    fn state(&self, after: u64) -> Reply {
        let v = self.output.read(after);
        Reply::State(TerminalState {
            output: v["output"].as_str().unwrap().into(),
            cursor: v["cursor"].as_u64().unwrap(),
            truncated: v["truncated"].as_bool().unwrap(),
            reset: v["reset"].as_bool().unwrap(),
            cwd: self.info().cwd,
            shell: self.info().shell,
            running: self.running,
            exit_code: None,
            message: String::new(),
        })
    }
}
#[async_trait::async_trait]
impl bridge_app::RemoteTerminal for Channel {
    async fn request(&mut self, action: Action) -> anyhow::Result<Reply> {
        match action {
            Action::Inspect { directory } => {
                self.scope = directory;
                Ok(Reply::Info(self.info()))
            }
            Action::Open { expected, .. } => {
                assert_eq!(expected, self.info().target);
                assert!(!self.opened);
                self.factory.opens.fetch_add(1, Ordering::AcqRel);
                self.factory.entered.notify_one();
                if self.factory.blocked.load(Ordering::Acquire) {
                    self.factory.gate.notified().await;
                }
                self.opened = true;
                Ok(self.state(0))
            }
            Action::Read { after, .. } => {
                tokio::time::sleep(Duration::from_millis(10)).await;
                Ok(self.state(after))
            }
            Action::StartCommand {
                expected, command, ..
            } => {
                assert_eq!(expected, self.info().target);
                assert!(!self.opened);
                assert_eq!(command, "fixture command");
                self.factory.opens.fetch_add(1, Ordering::AcqRel);
                self.factory.commands.fetch_add(1, Ordering::AcqRel);
                self.factory.entered.notify_one();
                if self.factory.blocked.load(Ordering::Acquire) {
                    self.factory.gate.notified().await;
                }
                self.opened = true;
                self.output.append("command 中文🙂\n".as_bytes());
                Ok(self.state(0))
            }
            Action::StopCommand { after } => {
                if self.running {
                    self.output.append(b"stopped\n");
                }
                self.running = false;
                Ok(self.state(after))
            }
            Action::Input { input_id, data } => {
                self.receipts.write(input_id.as_u128(), &data, |_| {
                    self.factory.inputs.fetch_add(1, Ordering::AcqRel);
                    Ok(())
                })?;
                if self.output.cursor() == 0 {
                    self.output.append("remote 中文🙂".as_bytes());
                }
                Ok(Reply::Accepted)
            }
            Action::Resize { .. } => Ok(Reply::Resized),
            _ => Ok(Reply::Rejected),
        }
    }
    async fn close(&mut self) -> anyhow::Result<()> {
        if !self.closed {
            self.closed = true;
            self.factory.closes.fetch_add(1, Ordering::AcqRel);
        }
        Ok(())
    }
}
#[async_trait::async_trait]
impl bridge_app::RemoteLibraryFactory for TerminalFactory {
    fn open(&self, _alias: &str) -> anyhow::Result<Arc<dyn bridge_app::RemoteLibrary>> {
        anyhow::bail!("history must not authorize terminal")
    }
    async fn terminal(
        &self,
        alias: &str,
        thread: Uuid,
    ) -> anyhow::Result<Box<dyn bridge_app::RemoteTerminal>> {
        assert_eq!(alias, "isolated-ssh");
        self.channels.fetch_add(1, Ordering::AcqRel);
        Ok(Box::new(Channel {
            factory: self.clone(),
            thread,
            output: Output::default(),
            receipts: InputReceipts::default(),
            opened: false,
            closed: false,
            running: true,
            scope: Scope::Project,
        }))
    }
}
fn fixture() -> (ApiFixture, TerminalFactory) {
    let mut f = api_fixture(None);
    let factory = TerminalFactory::default();
    Arc::get_mut(&mut f.service).unwrap().remote_library_factory = Some(Arc::new(factory.clone()));
    seed_managed_ssh_hosts(
        &f,
        json!([{"hostId":"remote:terminal","alias":"isolated-ssh","displayName":"Fixture"}]),
    );
    (f, factory)
}
fn url(thread: Uuid) -> String {
    format!("/api/sessions/{thread}/terminal?host=remote%3Aterminal&mode=pty")
}

#[tokio::test]
async fn remote_terminal_binds_saved_host_login_and_uuid_without_local_fallback() {
    let (f, factory) = fixture();
    let thread = Uuid::new_v4();
    let id = Uuid::new_v4();
    let url = url(thread);
    let (_, info) = api_request(&f, Method::GET, &url, Value::Null).await;
    assert_eq!(info["cwd"], "/remote/project");
    assert_eq!(info["host"], "remote:terminal");
    let open = json!({"action":"open","id":id,"cols":80,"rows":24});
    for _ in 0..2 {
        let (status, value) = api_request(&f, Method::POST, &url, open.clone()).await;
        assert_eq!(status, StatusCode::OK, "{value}");
    }
    assert_eq!(factory.opens.load(Ordering::Acquire), 1);
    let (status, _) = api_request(
        &f,
        Method::POST,
        &url,
        json!({"action":"open","id":id,"cols":81,"rows":24}),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    let input = json!({"action":"input","id":id,"inputId":Uuid::new_v4(),"data":"echo fixture\n"});
    for _ in 0..2 {
        assert_eq!(
            api_request(&f, Method::POST, &url, input.clone()).await.0,
            StatusCode::OK
        );
    }
    assert_eq!(factory.inputs.load(Ordering::Acquire), 1);
    let read = format!("{url}&id={id}&after=0&waitMs=1000");
    let (_, value) = api_request(&f, Method::GET, &read, Value::Null).await;
    assert_eq!(value["output"], "remote 中文🙂");
    let other = read.replace("remote%3Aterminal", "remote%3Aunknown");
    assert_ne!(
        api_request(&f, Method::GET, &other, Value::Null).await.0,
        StatusCode::OK
    );
    let (status,_)=api_request(&f,Method::POST,&url,json!({"action":"open","id":Uuid::new_v4(),"cols":80,"rows":24,"cwd":"/attacker","alias":"elsewhere"})).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let req = Request::builder()
        .method(Method::POST)
        .uri(&url)
        .header("host", "127.0.0.1:18765")
        .header("cookie", &f.cookie)
        .header("content-type", "application/json")
        .body(Body::from(open.to_string()))
        .unwrap();
    assert_eq!(
        router(f.service.clone())
            .oneshot(req)
            .await
            .unwrap()
            .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        api_request(&f, Method::POST, &url, json!({"action":"close","id":id}))
            .await
            .0,
        StatusCode::OK
    );
    assert_eq!(
        api_request(&f, Method::POST, &url, open).await.1["running"],
        false
    );
    f.service.terminals.shutdown().await;
}

#[tokio::test]
async fn remote_terminal_revokes_host_changes_and_cancels_an_unconfirmed_open() {
    for command_mode in [false, true] {
        let (f, factory) = fixture();
        let thread = Uuid::new_v4();
        let url = if command_mode {
            url(thread).replace("mode=pty", "mode=command")
        } else {
            url(thread)
        };
        let id = Uuid::new_v4();
        let payload = |id: Uuid| {
            if command_mode {
                json!({"action":"start","id":id,"command":"fixture command"})
            } else {
                json!({"action":"open","id":id,"cols":80,"rows":24})
            }
        };
        factory.blocked.store(true, Ordering::Release);
        let entered = factory.entered.notified();
        let cookie = f.cookie.clone();
        let csrf = f.csrf.clone();
        let service = f.service.clone();
        let open_url = url.clone();
        let opening_body = payload(id);
        let opening = tokio::spawn(async move {
            router(service)
                .oneshot(
                    Request::builder()
                        .method(Method::POST)
                        .uri(open_url)
                        .header("host", "127.0.0.1:18765")
                        .header("cookie", cookie)
                        .header("origin", "http://127.0.0.1:18765")
                        .header("x-csrf-token", csrf)
                        .header("content-type", "application/json")
                        .body(Body::from(opening_body.to_string()))
                        .unwrap(),
                )
                .await
                .unwrap()
                .status()
        });
        tokio::time::timeout(Duration::from_secs(5), entered)
            .await
            .unwrap();
        tokio::time::timeout(Duration::from_secs(5), f.service.terminals.stop_all(false))
            .await
            .unwrap();
        assert_eq!(opening.await.unwrap(), StatusCode::CONFLICT);
        factory.blocked.store(false, Ordering::Release);
        // The unknown open remains a tombstone, even after the service is enabled.
        assert_eq!(
            api_request(&f, Method::POST, &url, payload(id)).await.0,
            StatusCode::CONFLICT
        );
        let fresh = Uuid::new_v4();
        assert_eq!(
            api_request(&f, Method::POST, &url, payload(fresh)).await.0,
            StatusCode::OK
        );
        let db = rusqlite::Connection::open(
            f.service
                .profile
                .codex_home
                .join(".codex-global-state.sqlite"),
        )
        .unwrap();
        db.execute("UPDATE settings SET value='[]'", []).unwrap();
        drop(db);
        assert_eq!(
            api_request(
                &f,
                Method::GET,
                &format!("{url}&id={fresh}&after=0"),
                Value::Null
            )
            .await
            .0,
            StatusCode::NOT_FOUND
        );
        f.service.terminals.shutdown().await;
        assert_eq!(factory.opens.load(Ordering::Acquire), 2);
        assert_eq!(factory.closes.load(Ordering::Acquire), 2);
    }
}

#[tokio::test]
async fn remote_terminal_logout_closes_only_its_login_and_disabled_entry_closes_the_rest() {
    let (mut f, factory) = fixture();
    let url = url(Uuid::new_v4());
    let id = Uuid::new_v4();
    let open = json!({"action":"open","id":id,"cols":80,"rows":24});
    let read = format!("{url}&id={id}&after=0&waitMs=0");
    assert_eq!(
        api_request(&f, Method::POST, &url, open.clone()).await.0,
        StatusCode::OK
    );
    let first = (f.cookie.clone(), f.csrf.clone());
    let (cookie, _) = f
        .service
        .auth
        .create(
            &HeaderMap::new(),
            12,
            "127.0.0.1".parse().unwrap(),
            LoginProof::VerifiedPassword,
        )
        .unwrap();
    f.cookie = cookie.split(';').next().unwrap().into();
    let mut headers = HeaderMap::new();
    headers.insert("cookie", f.cookie.parse().unwrap());
    f.csrf = f.service.auth.session(&headers).unwrap().csrf;
    let second = (f.cookie.clone(), f.csrf.clone());
    assert_eq!(
        api_request(&f, Method::GET, &read, Value::Null).await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        api_request(&f, Method::POST, &url, open).await.0,
        StatusCode::OK
    );
    (f.cookie, f.csrf) = first;
    assert_eq!(
        api_request(&f, Method::POST, "/api/logout", json!({}))
            .await
            .0,
        StatusCode::OK
    );
    tokio::time::timeout(Duration::from_secs(5), async {
        while factory.closes.load(Ordering::Acquire) != 1 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(
        api_request(&f, Method::GET, &read, Value::Null).await.0,
        StatusCode::UNAUTHORIZED
    );
    (f.cookie, f.csrf) = second;
    assert_eq!(
        api_request(&f, Method::GET, &read, Value::Null).await.1["running"],
        true
    );
    f.service.codex_enabled.store(false, Ordering::Release);
    tokio::time::timeout(Duration::from_secs(5), async {
        while factory.closes.load(Ordering::Acquire) != 2 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(factory.opens.load(Ordering::Acquire), 2);
    assert_eq!(
        api_request(&f, Method::GET, &read, Value::Null).await.0,
        StatusCode::FORBIDDEN
    );
    f.service.terminals.shutdown().await;
}

#[tokio::test]
#[ignore = "Playwright owns the private listener and signals cleanup on stdin"]
async fn serve() -> anyhow::Result<()> {
    use std::{
        io::Write,
        net::{Ipv4Addr, SocketAddr},
    };
    anyhow::ensure!(std::env::var("CMB_SSH_TERMINAL_BROWSER").as_deref() == Ok("1"));
    let (mut f, factory) = fixture();
    let thread = Uuid::new_v4();
    seed_codex_history(&f, thread);
    let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
    let origin = format!("http://{}", listener.local_addr()?);
    let service = Arc::get_mut(&mut f.service).context("shared fixture")?;
    service.origin.clone_from(&origin);
    service.profile.username = "fixture".into();
    service.profile.set_password("session-transfer-test-only")?;
    println!(
        "CMB_TRANSFER_READY {}",
        json!({"origin":origin,"thread":thread})
    );
    std::io::stdout().flush()?;
    let server = axum::serve(
        listener,
        router(f.service.clone()).into_make_service_with_connect_info::<SocketAddr>(),
    );
    let closed = tokio::task::spawn_blocking(|| std::io::stdin().read_line(&mut String::new()));
    tokio::select! {
        done=closed=>{done??;},
        done=std::future::IntoFuture::into_future(server)=>{done?;anyhow::bail!("unexpected server exit");},
    }
    f.service.shutdown.cancel();
    f.service.terminals.shutdown().await;
    anyhow::ensure!(
        factory.opens.load(Ordering::Acquire) == 1,
        "browser reopened the SSH shell"
    );
    anyhow::ensure!(
        factory.inputs.load(Ordering::Acquire) > 0 || factory.commands.load(Ordering::Acquire) == 1,
        "browser did not send terminal input"
    );
    anyhow::ensure!(
        factory.closes.load(Ordering::Acquire) == factory.channels.load(Ordering::Acquire),
        "terminal was not collected"
    );
    Ok(())
}
