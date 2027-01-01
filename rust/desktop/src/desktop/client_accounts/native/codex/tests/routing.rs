//! Exercise the registered Windows runtime and the real account commands with
//! a synthetic model. Only this subprocess can see the disposable Codex home.
use super::*;
use bridge_codex::app_server_stdio::StdioAppServer;
use tokio::sync::mpsc::UnboundedReceiver;

const COMPLETED: &str = concat!(
    "data: {\"type\":\"response.completed\",\"response\":{\"id\":\"resp_fixture\",",
    "\"object\":\"response\",\"status\":\"completed\",\"output\":[],",
    "\"usage\":{\"input_tokens\":1,\"output_tokens\":0,\"total_tokens\":1}}}\n\n"
);

async fn rpc(server: &mut StdioAppServer, method: &str, params: Value) -> Result<Value> {
    server
        .request(method, params)
        .await
        .map_err(|_| anyhow::anyhow!("routing fixture failed at {method}"))
}

async fn turn(
    server: &mut StdioAppServer,
    thread: &str,
    calls: &mut UnboundedReceiver<String>,
) -> Result<()> {
    let started = rpc(
        server,
        "turn/start",
        json!({
            "threadId":thread,
            "input":[{"type":"text","text":"Local routing fixture"}]
        }),
    )
    .await?;
    let id = started["turn"]["id"].as_str().context("missing turn ID")?;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    loop {
        let read = rpc(
            server,
            "thread/turns/list",
            json!({"threadId":thread,"sortDirection":"desc","itemsView":"notLoaded","limit":1}),
        )
        .await?;
        let state = read["data"]
            .as_array()
            .context("missing turns")?
            .iter()
            .find(|row| row["id"] == id)
            .and_then(|row| row["status"].as_str());
        if state == Some("completed") {
            break;
        }
        // A persisted snapshot can show an interrupted turn while the live
        // owner is settling it. Re-read the same ID, never submit a new turn.
        ensure!(
            matches!(state, None | Some("inProgress" | "interrupted"))
                && tokio::time::Instant::now() < deadline,
            "native routing turn did not complete: {state:?}"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let mut received = 0;
    while let Ok(headers) = calls.try_recv() {
        if headers.starts_with("GET ") {
            continue;
        }
        ensure!(
            headers.starts_with("POST /v1/responses "),
            "unexpected model request"
        );
        ensure!(
            headers
                .lines()
                .any(|line| line.split_once(':').is_some_and(|(key, value)| {
                    key.eq_ignore_ascii_case("authorization")
                        && value.trim() == "Bearer test-only-routing"
                })),
            "wrong model credential"
        );
        received += 1;
    }
    ensure!(received == 1, "expected one request, observed {received}");
    Ok(())
}

async fn existing_thread(
    home: &Path,
    root: &Path,
    base: &str,
    calls: &mut UnboundedReceiver<String>,
) -> Result<String> {
    fs::write(
        home.join("config.toml"),
        format!(
            "cli_auth_credentials_store='file'\nmodel='gpt-5.4'\nopenai_base_url='{base}/v1'\n"
        ),
    )?;
    fs::write(
        home.join("auth.json"),
        br#"{"auth_mode":"apikey","OPENAI_API_KEY":"test-only-routing"}"#,
    )?;
    let mut server = launch(home, root).await?;
    let result = rpc(
        &mut server,
        "thread/start",
        json!({"cwd":root,"modelProvider":"openai","historyMode":"paginated"}),
    )
    .await?;
    let id = result["thread"]["id"]
        .as_str()
        .context("missing original thread ID")?;
    rpc(
        &mut server,
        "thread/name/set",
        json!({"threadId":id,"name":"Routing fixture"}),
    )
    .await?;
    turn(&mut server, id, calls)
        .await
        .context("original thread")?;
    server
        .close()
        .await
        .map_err(|_| anyhow::anyhow!("close original app-server"))?;
    Ok(id.to_owned())
}

pub(super) async fn exercise(console: &Console, home: &Path, root: &Path) -> Result<()> {
    let (base, mut calls) = crate::desktop::tests::serve_http_fixture(|headers| {
        if headers.starts_with("POST /v1/responses ") {
            ("text/event-stream", COMPLETED)
        } else {
            ("application/json", r#"{"data":[]}"#)
        }
    })
    .await?;
    let existing = existing_thread(home, root, &base, &mut calls).await?;
    fs::write(home.join("auth.json"), AUTH)?;
    let original = format!("forced_login_method='chatgpt'\n{CONFIG}");
    fs::write(home.join("config.toml"), &original)?;
    let before = list(console).await?;
    console
        .action(
            "accounts",
            json!({
                "action":"addApi","entry":"desktop",
                "name":"Routing","baseUrl":format!("{base}/v1"),"model":"gpt-5.4",
                "apiKey":"test-only-routing","expectedRevision":before["apiArchiveRevision"]
            }),
        )
        .await?;
    let ready = list(console).await?;
    let active = console.action("accounts", select(&ready, 0)).await?;
    ensure!(!active.to_string().contains("test-only"));
    let text = fs::read_to_string(home.join("config.toml"))?;
    ensure!(
        text.contains("# preserve this comment")
            && text.contains("shell_tool = true")
            && !text.contains("test-only")
    );
    let scan = console
        .action(
            "accounts",
            json!({
                "entry":"desktop","action":"scan","source":"",
                "expectedRevision":active["apiArchiveRevision"]
            }),
        )
        .await?;
    ensure!(
        !scan.to_string().contains("test-only") && scan["discovery"]["candidates"] == json!([])
    );
    let mut server = launch(home, root).await?;
    let config = rpc(&mut server, "config/read", json!({"includeLayers":false})).await?;
    ensure!(config["config"]["forced_login_method"] == "api");
    for provider in ["openai", "bridge_api"] {
        let mut params = json!({"cwd":root,"model":"gpt-5.4","approvalPolicy":"never","historyMode":"paginated"});
        if provider == "openai" {
            params["modelProvider"] = json!(provider);
        }
        let response = rpc(&mut server, "thread/start", params).await?;
        ensure!(response["thread"]["modelProvider"] == provider);
        let id = response["thread"]["id"]
            .as_str()
            .context("missing native thread")?;
        turn(&mut server, id, &mut calls).await.context(provider)?;
    }
    let resumed = rpc(
        &mut server,
        "thread/resume",
        json!({
            "threadId":existing,"model":"gpt-5.4","excludeTurns":true,
            "modelProvider":"openai","approvalPolicy":"never"
        }),
    )
    .await?;
    ensure!(resumed["thread"]["modelProvider"] == "openai" && resumed["thread"]["id"] == existing);
    turn(&mut server, &existing, &mut calls)
        .await
        .context("resumed thread")?;
    server
        .close()
        .await
        .map_err(|_| anyhow::anyhow!("close second app-server"))?;
    let current = list(console).await?;
    console.action("accounts", select(&current, 1)).await?;
    ensure!(
        fs::read_to_string(home.join("config.toml"))? == original
            && fs::read(home.join("auth.json"))? == AUTH
    );
    fs::write(root.join("routing-confirmed"), b"ok")?;
    Ok(())
}
