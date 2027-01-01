#![cfg(target_os = "macos")]
//! Opt-in acceptance against a separate, signed App copy and synthetic model.
use anyhow::{Context, Result, ensure};
use bridge_codex::{
    app_server::{AppServerClient, Incoming},
    hosted::unix::{self, HostedEndpoint},
};
use bridge_platform::codex_hosted_unix::{UnixProcess, application::Application};
use serde_json::{Value, json};
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Stdio,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    process::Command,
    sync::Notify,
    time::{sleep, timeout},
};
const LIMIT: Duration = Duration::from_secs(15);

#[derive(Default)]
struct AppCleanup(Option<UnixProcess>);
impl Drop for AppCleanup {
    fn drop(&mut self) {
        if let Some(process) = &self.0
            && process.verify().is_ok()
        {
            let _ = std::process::Command::new("/bin/kill")
                .args(["-TERM", &process.pid.to_string()])
                .status();
        }
    }
}

async fn request(client: &AppServerClient, method: &str, params: Value) -> Result<Value> {
    Ok(client
        .request(client.generation(), method, params, LIMIT, None)
        .await?)
}

async fn http_request(socket: &mut TcpStream) -> Result<String> {
    let mut bytes = Vec::new();
    loop {
        let mut chunk = [0; 8192];
        let count = socket.read(&mut chunk).await?;
        ensure!(
            count > 0 && bytes.len() + count <= 1024 * 1024,
            "invalid fixture request"
        );
        bytes.extend_from_slice(&chunk[..count]);
        if let Some(end) = bytes.windows(4).position(|w| w == b"\r\n\r\n") {
            let headers = String::from_utf8(bytes[..end].to_vec())?;
            let length = headers
                .lines()
                .filter_map(|l| l.split_once(':'))
                .find(|(key, _)| key.eq_ignore_ascii_case("content-length"))
                .map(|(_, value)| value.trim().parse::<usize>())
                .transpose()?
                .unwrap_or(0);
            if bytes.len() >= end + 4 + length {
                return Ok(headers);
            }
        }
    }
}

fn approval() -> String {
    let arguments = json!({
        "cmd":"touch hosted-approval-probe", "sandbox_permissions":"require_escalated",
        "justification":"Request approval for the isolated Mac Hosted cancellation probe."
    });
    let call = json!({"type":"response.output_item.done","output_index":0,"item":{
        "type":"function_call","name":"exec_command","arguments":arguments.to_string(),
        "id":"fc_mac","call_id":"call_mac"
    }});
    format!("data: {call}\n\n{}", completed())
}
fn completed() -> String {
    let done = json!({"type":"response.completed","response":{
        "id":"resp_mac","object":"response","status":"completed","output":[],
        "usage":{"input_tokens":1,"output_tokens":1,"total_tokens":2}
    }});
    format!("data: {done}\n\n")
}

struct Model {
    calls: Arc<AtomicUsize>,
    requested: Arc<Notify>,
    release: Arc<Notify>,
    task: tokio::task::JoinHandle<()>,
}
impl Drop for Model {
    fn drop(&mut self) {
        self.task.abort();
    }
}
async fn model(home: &Path) -> Result<Model> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let port = listener.local_addr()?.port();
    fs::write(
        home.join("config.toml"),
        format!(
            r#"cli_auth_credentials_store = "file"
model_provider = "bridge_api"
model = "fixture-model"
approval_policy = "on-request"
sandbox_mode = "read-only"
[model_providers.bridge_api]
name = "Isolated signed App fixture"
base_url = "http://127.0.0.1:{port}/v1"
requires_openai_auth = true
wire_api = "responses"
"#
        ),
    )?;
    fs::write(
        home.join("auth.json"),
        br#"{"auth_mode":"apikey","OPENAI_API_KEY":"synthetic-mac-hosted-key"}"#,
    )?;
    let calls = Arc::new(AtomicUsize::new(0));
    let requested = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let (counter, seen, unblock) = (calls.clone(), requested.clone(), release.clone());
    let task = tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let (counter, seen, unblock) = (counter.clone(), seen.clone(), unblock.clone());
            tokio::spawn(async move {
                let headers = http_request(&mut socket).await?;
                let (kind, body) = if headers.starts_with("POST /v1/responses ") {
                    let index = counter.fetch_add(1, Ordering::SeqCst);
                    if index == 0 {
                        seen.notify_one();
                        unblock.notified().await;
                    }
                    (
                        "text/event-stream",
                        if index == 1 { approval() } else { completed() },
                    )
                } else {
                    ("application/json", json!({"data":[{"id":"fixture-model","object":"model","owned_by":"fixture"}]}).to_string())
                };
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                socket.write_all(response.as_bytes()).await?;
                Ok::<_, anyhow::Error>(())
            });
        }
    });
    Ok(Model {
        calls,
        requested,
        release,
        task,
    })
}

async fn script(pid: u32, body: &str) -> Result<String> {
    let source = format!(
        "tell application \"System Events\"\nset p to first application process whose unix id is {pid}\ntell p\n{body}\nend tell\nend tell"
    );
    let output = timeout(
        LIMIT,
        Command::new("/usr/bin/osascript")
            .args(["-e", &source])
            .output(),
    )
    .await??;
    ensure!(
        output.status.success(),
        "isolated App accessibility: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(String::from_utf8(output.stdout)?)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "set a separate signed CMB_TEST_CODEX_APP_COPY and CMB_TEST_HOSTED_ADAPTER; requires an unlocked Mac GUI with accessibility"]
async fn signed_app_window_shares_native_writer_send_stop_and_approval() -> Result<()> {
    signed_app_acceptance(true).await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "set a separate signed CMB_TEST_CODEX_APP_COPY and CMB_TEST_HOSTED_ADAPTER; requires Mac accessibility"]
async fn signed_app_native_writer_send_stop_approval_and_menu_exit() -> Result<()> {
    signed_app_acceptance(false).await
}

async fn signed_app_acceptance(require_window: bool) -> Result<()> {
    if require_window {
        let console = timeout(
            LIMIT,
            Command::new("/usr/sbin/ioreg")
                .args(["-n", "Root", "-d1"])
                .output(),
        )
        .await??;
        ensure!(console.status.success() && console.stdout.len() <= 1024 * 1024);
        ensure!(
            String::from_utf8(console.stdout)?.contains("\"IOConsoleLocked\" = No"),
            "visible App acceptance requires an unlocked Mac GUI"
        );
    }
    let copy = PathBuf::from(env::var_os("CMB_TEST_CODEX_APP_COPY").context("App copy required")?)
        .canonicalize()?;
    let app = Application::open(&copy)?;
    let installed = Application::discover(None)?;
    ensure!(
        app.application() != installed.application() && app.stopped()?,
        "use an idle, separate signed App copy"
    );
    for (source, target) in [
        (installed.application(), app.application()),
        (installed.native(), app.native()),
    ] {
        ensure!(
            fs::read(source)? == fs::read(target)?,
            "signed App copy differs from installation"
        );
    }
    let scratch = tempfile::Builder::new()
        .prefix("mac-")
        .tempdir_in(fs::canonicalize("/tmp")?)?;
    let root = scratch.path().canonicalize()?;
    if env::var_os("CMB_TEST_KEEP_PROFILE").is_some() {
        eprintln!("Isolated acceptance profile: {}", root.display());
        let _ = scratch.keep();
    }
    let home = root.join("home");
    let ui = root.join("ui");
    fs::create_dir(&home)?;
    fs::create_dir(&ui)?;
    let provider = model(&home).await?;
    let auth = fs::read(home.join("auth.json"))?;
    let config = fs::read(home.join("config.toml"))?;
    let source =
        PathBuf::from(env::var_os("CMB_TEST_HOSTED_ADAPTER").context("Hosted adapter required")?)
            .canonicalize()?;
    let adapter = unix::prepare(
        &home,
        app.application(),
        app.native(),
        &source,
        &env::current_exe()?,
    )?;
    let mut launch = std::process::Command::new(app.application());
    let mut child = launch
        .current_dir(app.application().parent().context("App parent missing")?)
        .arg(format!("--user-data-dir={}", ui.display()))
        .args([
            "--disable-background-networking",
            "--proxy-server=http://127.0.0.1:1",
            "--force-renderer-accessibility",
            "--lang=en-US",
        ])
        .env("CODEX_HOME", &home)
        .env("CODEX_SQLITE_HOME", &home)
        .env("CODEX_CLI_PATH", &adapter)
        .env("CODEX_ELECTRON_USER_DATA_PATH", &ui)
        .env("NO_PROXY", "127.0.0.1,localhost")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::from(fs::File::create(root.join("app-stderr.log"))?))
        .spawn()?;
    let mut cleanup = AppCleanup::default();
    eprintln!("Isolated signed Mac App started with PID {}", child.id());
    let endpoint = timeout(Duration::from_secs(65), async {
        loop {
            ensure!(
                child.try_wait()?.is_none(),
                "signed App exited before handshake"
            );
            if cleanup.0.is_none() {
                cleanup.0 = app.launched_process(&child)?;
            }
            if let Some(endpoint) = HostedEndpoint::discover(&home)? {
                return Ok::<_, anyhow::Error>(endpoint);
            }
            sleep(Duration::from_millis(200)).await;
        }
    })
    .await
    .context("signed App did not load Hosted adapter")??;
    let chain = endpoint.processes();
    let pid = chain.app.pid;
    ensure!(
        cleanup
            .0
            .as_ref()
            .is_some_and(|process| process == &chain.app)
            && chain.app.image_path == app.application()
            && chain.native.image_path == app.native()
    );
    endpoint.verify()?;
    timeout(Duration::from_secs(60), async {
        let mut last = String::new();
        let mut requested_window = false;
        loop {
            chain.app.verify()?;
            let menus = script(pid, "return name of every menu bar item of menu bar 1").await?;
            let windows = script(pid, "return count of windows")
                .await?
                .trim()
                .parse::<usize>()?;
            let current = format!("windows={windows}, menus={}", menus.trim());
            if last != current {
                eprintln!("Isolated Mac UI: {current}");
                last = current;
            }
            if require_window && windows == 0 && !requested_window {
                let file_menu = if menus.contains("File") {
                    Some("File")
                } else if menus.contains("文件") {
                    Some("文件")
                } else {
                    None
                };
                if let Some(file_menu) = file_menu {
                    let items = script(
                        pid,
                        &format!("return name of every menu item of menu 1 of menu bar item \"{file_menu}\" of menu bar 1"),
                    ).await?;
                    eprintln!("Isolated Mac File menu: {}", items.trim());
                    let action = ["New Window", "New Codex Window", "新建窗口", "新窗口", "新建 Codex 窗口"]
                        .into_iter()
                        .find(|name| items.split(", ").any(|item| item.trim() == *name));
                    if let Some(action) = action {
                        chain.app.verify()?;
                        script(pid, &format!("set frontmost to true\nclick menu item \"{action}\" of menu 1 of menu bar item \"{file_menu}\" of menu bar 1")).await?;
                    }
                    requested_window = true;
                }
            }
            if (!require_window || windows > 0)
                && (menus.contains("File") || menus.contains("文件"))
            {
                return Ok::<_, anyhow::Error>(());
            }
            sleep(Duration::from_millis(250)).await;
        }
    })
    .await
    .context("signed App menu or required window did not become ready")??;
    if require_window {
        eprintln!("Verified signed App window, menu and kernel process chain");
    } else {
        eprintln!(
            "Verified signed App menu and kernel process chain; window acceptance remains separate"
        );
    }
    let client = endpoint.connect(LIMIT).await?;
    let observer = endpoint.connect(LIMIT).await?;
    let mut events = client.subscribe();
    let created = request(&client, "thread/start", json!({"cwd":home,"model":"fixture-model","modelProvider":"bridge_api","approvalPolicy":"on-request","sandbox":"read-only"})).await?;
    let thread = created["thread"]["id"].as_str().context("thread missing")?;
    let read = request(
        &observer,
        "thread/read",
        json!({"threadId":thread,"includeTurns":false}),
    )
    .await?;
    ensure!(read["thread"]["id"] == thread && read["thread"]["modelProvider"] == "bridge_api");
    let start = request(&client, "turn/start", json!({"threadId":thread,"input":[{"type":"text","text":"isolated Mac send and stop","text_elements":[]}]})).await?;
    let turn = start["turn"]["id"].as_str().context("turn missing")?;
    timeout(LIMIT, provider.requested.notified())
        .await
        .context("native turn never reached isolated model")?;
    request(
        &client,
        "turn/interrupt",
        json!({"threadId":thread,"turnId":turn}),
    )
    .await?;
    provider.release.notify_one();
    timeout(LIMIT, async {
        loop {
            if let Incoming::Message { value, .. } = events.recv().await?
                && value["method"] == "turn/completed"
                && value["params"]["turn"]["id"] == turn
            {
                ensure!(value["params"]["turn"]["status"] == "interrupted");
                return Ok::<_, anyhow::Error>(());
            }
        }
    })
    .await
    .context("interrupted native turn did not complete")??;
    request(&client, "turn/start", json!({"threadId":thread,"input":[{"type":"text","text":"isolated Mac approval","text_elements":[]}]})).await?;
    let id = timeout(LIMIT, async {
        loop {
            if let Incoming::Message { value, .. } = events.recv().await?
                && value["method"] == "item/commandExecution/requestApproval"
            {
                ensure!(value["params"]["threadId"] == thread);
                return Ok::<_, anyhow::Error>(value["id"].clone());
            }
        }
    })
    .await
    .context("native approval missing")??;
    client
        .respond_to_server_request(client.generation(), &id, json!({"decision":"cancel"}))
        .await?;
    ensure!(!home.join("hosted-approval-probe").exists());
    ensure!(provider.calls.load(Ordering::SeqCst) == 2);
    eprintln!(
        "Verified shared writer read, model send, interrupt and native approval cancellation"
    );
    unix::set_enabled(&home, false)?;
    timeout(LIMIT, async {
        while client.is_connected() || observer.is_connected() {
            sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .context("private controls did not disconnect after revocation")?;
    ensure!(HostedEndpoint::discover(&home)?.is_none());
    chain.app.verify()?;
    chain.native.verify()?;
    ensure!(
        fs::read(home.join("auth.json"))? == auth && fs::read(home.join("config.toml"))? == config
    );
    let quit = script(
        pid,
        "return name of every menu item of menu 1 of menu bar item 2 of menu bar 1",
    )
    .await?;
    let actions = [
        "Quit ChatGPT",
        "Quit Codex",
        "退出 ChatGPT",
        "退出 Codex",
        "退出ChatGPT",
        "退出Codex",
    ];
    let action = actions
        .into_iter()
        .find(|name| quit.split(", ").any(|item| item.trim() == *name))
        .context("isolated App Quit menu unavailable")?;
    chain.app.verify()?;
    script(
        pid,
        &format!("click menu item \"{action}\" of menu 1 of menu bar item 2 of menu bar 1"),
    )
    .await?;
    ensure!(
        timeout(Duration::from_secs(20), async {
            loop {
                if let Some(status) = child.try_wait()? {
                    return Ok::<_, anyhow::Error>(status);
                }
                sleep(Duration::from_millis(100)).await;
            }
        })
        .await
        .context("isolated App did not exit after its Quit menu action")??
        .success()
    );
    timeout(LIMIT, async {
        while !app.stopped()? {
            sleep(Duration::from_millis(50)).await;
        }
        Ok::<_, anyhow::Error>(())
    })
    .await
    .context("isolated App children did not finish after normal exit")??;
    cleanup.0 = None;
    eprintln!(
        "Verified private-control revocation, preserved credentials and normal isolated App menu exit"
    );
    Ok(())
}
