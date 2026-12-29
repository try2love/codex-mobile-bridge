//! Drive the actual desktop commands against a private daemon and a loopback model.
use super::*;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    mpsc,
};

const COMPLETED: &str = concat!(
    "data: {\"type\":\"response.completed\",\"response\":{\"id\":\"resp_fixture\",",
    "\"object\":\"response\",\"status\":\"completed\",\"output\":[],",
    "\"usage\":{\"input_tokens\":1,\"output_tokens\":0,\"total_tokens\":1}}}\n\n"
);

async fn exercise(home: &Path, calls: &AtomicUsize, unblock: mpsc::Sender<()>) -> Result<()> {
    let console = Console::new(Directory::open(home.join("bridge"))?, home.to_owned())?;
    let thread = seed_cli_project(&console, home).await?;
    let status = || console.action("codexSessionStatus", json!({"thread":thread}));
    let modes = || console.action("codexSessionModes", json!({"thread":thread}));
    ensure!(status().await?["loaded"] == true);
    ensure!(modes().await.is_err());
    console
        .action(
            "codexSessionResume",
            json!({"thread":thread,"activate":true}),
        )
        .await?;
    let sent = console
        .action(
            "codexSessionSend",
            json!({
                "thread":thread,"id":Uuid::new_v4(),"text":"Local test message", "workMode":"plan"
            }),
        )
        .await?;
    ensure!(sent["status"] == "accepted", "initial send: {sent}");
    tokio::time::timeout(Duration::from_secs(15), async {
        while calls.load(Ordering::SeqCst) == 0 {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .context("initial model request")?;
    let active = status().await?;
    let turn = active["turn"].as_str().context("expected an active turn")?;
    ensure!(modes().await?["resumeTurnId"].is_null());
    let stop = console
        .action(
            "codexSessionStop",
            json!({
                "thread":thread,"id":Uuid::new_v4(),"turn":turn
            }),
        )
        .await?;
    unblock.send(())?;
    ensure!(stop["status"] == "accepted", "interrupt: {stop}");
    tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            let view = modes().await?;
            if view["resumeTurnId"] == turn && view["capabilities"]["resumeTask"] == true {
                ensure!(view["collaborationMode"] == "plan");
                return Ok::<_, anyhow::Error>(());
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .context("expected interrupted turn to become eligible")??;
    let action = "codexSessionContinueTask";
    let request = |target: &str| json!({"thread":thread, "id":Uuid::new_v4(), "turnId":target});
    ensure!(console.action(action, request("stale")).await?["status"] == "rejected");
    let input = request(turn);
    for body in [input.clone(), input, request(turn)] {
        let response = console.action(action, body).await?;
        ensure!(response["status"] == "accepted", "continuation: {response}");
    }
    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            let view = status().await?;
            if calls.load(Ordering::SeqCst) >= 2 && view["status"] == "idle" {
                return Ok::<_, anyhow::Error>(());
            }
            tokio::time::sleep(Duration::from_millis(120)).await;
        }
    })
    .await
    .context("continued turn did not finish")??;
    ensure!(
        calls.load(Ordering::SeqCst) == 2,
        "unexpected duplicate turn"
    );
    let modes = modes().await?;
    ensure!(modes["resumeTurnId"].is_null());
    ensure!(
        modes["collaborationMode"] == "plan",
        "native plan was lost: {modes}"
    );
    let connections = || console.action("codexSessionConnections", Value::Null);
    let listed = connections().await?;
    let key = &listed["connections"][0]["key"];
    ensure!(listed["connections"][0]["sessionId"] == json!(thread));
    let release = json!({"mode":"wait", "connections":[key], "id":Uuid::new_v4()});
    let receipt = console
        .action("codexSessionRelease", release.clone())
        .await?;
    ensure!(receipt["id"] == release["id"]);
    let settled = async |id: &Value| -> Result<Value> {
        tokio::time::timeout(Duration::from_secs(20), async {
            loop {
                let list = connections().await?;
                let operation = list["operations"]
                    .as_array()
                    .context("missing operations")?
                    .iter()
                    .find(|row| row["id"] == *id)
                    .context("missing release receipt")?;
                let result = &operation["results"][0];
                let status = &result["status"];
                if !matches!(status.as_str(), Some("waiting" | "releasing")) {
                    ensure!(
                        matches!(status.as_str(), Some("released" | "detached")),
                        "release: {status}"
                    );
                    ensure!(result["key"] == *key && list["connections"] == json!([]));
                    return Ok(result.clone());
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        })
        .await
        .context("native unsubscribe")?
    };
    let result = settled(&release["id"]).await?;
    if result["status"] == "detached" {
        let check = json!({"mode":"check", "connections":[key], "id":Uuid::new_v4()});
        console.action("codexSessionRelease", check.clone()).await?;
        ensure!(settled(&check["id"]).await?["operationId"] == release["id"]);
    }
    ensure!(console.live_session(thread).await.is_err());
    console
        .action(
            "codexSessionResume",
            json!({"thread":thread,"activate":true}),
        )
        .await?;
    ensure!(connections().await?["connections"][0]["key"] != *key);
    let duplicate = console.action("codexSessionRelease", release).await?;
    ensure!(duplicate["results"][0]["key"] == *key);
    ensure!(calls.load(Ordering::SeqCst) == 2);
    console.live_session(thread).await?.close().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a packaged Windows x64 Codex daemon and a short temporary directory"]
async fn isolated_task_continuation() -> Result<()> {
    let (unblock, wait) = mpsc::channel();
    let calls = Arc::new(AtomicUsize::new(0));
    let counter = calls.clone();
    let (base, _requests) = serve_http_fixture(move |headers| {
        if !headers.starts_with("POST /v1/responses ") {
            return ("application/json", r#"{"data":[]}"#);
        }
        if counter.fetch_add(1, Ordering::SeqCst) == 0 {
            let _ = tokio::task::block_in_place(|| wait.recv_timeout(Duration::from_secs(30)));
        }
        ("text/event-stream", COMPLETED)
    })
    .await?;
    let root = tempfile::Builder::new().prefix("cmb-").tempdir()?;
    fs::write(
        root.path().join("config.toml"),
        format!(
            r#"
cli_auth_credentials_store = "file"
model_provider = "fixture"
model = "gpt-5.4"
check_for_update_on_startup = false
[model_providers.fixture]
name = "Local model"
base_url = "{base}/v1"
wire_api = "responses"
requires_openai_auth = true
supports_websockets = false
"#
        ),
    )?;
    fs::write(
        root.path().join("auth.json"),
        br#"{"auth_mode":"apikey","OPENAI_API_KEY":"test-only-continuation"}"#,
    )?;
    let fixture = Fixture::prepare(root)?;
    let checked = async {
        fixture.control("start")?;
        exercise(fixture.root.path(), &calls, unblock).await
    }
    .await;
    let stopped = fixture.control("stop");
    checked?;
    stopped
}
