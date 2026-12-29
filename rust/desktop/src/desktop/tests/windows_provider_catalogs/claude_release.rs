//! The loopback harness seeds an isolated plan session and holds its next model response.
use super::*;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a private Claude Code profile with a seeded session and loopback model"]
async fn isolated_claude_release() -> Result<()> {
    let session = Uuid::parse_str(&env::var("CMB_TEST_CLAUDE_RELEASE")?)?;
    let root = env::current_dir()?;
    ensure!(
        PathBuf::from(env::var_os("CLAUDE_CONFIG_DIR").context("missing test profile")?)
            == root.join("claude")
    );
    let endpoint = tauri::Url::parse(&env::var("ANTHROPIC_BASE_URL")?)?;
    ensure!(endpoint.scheme() == "http" && endpoint.host_str() == Some("127.0.0.1"));
    let id = format!("claude:local:{session}");
    let console = Console::new(Directory::open(root.join("bridge"))?, root.join("codex"))?;
    let connections = || console.action("claudeSessionConnections", Value::Null);
    let resume = async || -> Result<Value> {
        let detail = console.action("claudeHistory", json!({"id":id})).await?;
        console.action("claudeSessionResume", json!({
            "id":id, "operationId":Uuid::new_v4(), "profileIdentity":detail["profileIdentity"],
            "sessionGuard":detail["sessionGuard"]
        })).await
    };
    ensure!(connections().await?["connections"] == json!([]));
    let first = resume().await?;
    ensure!(first["status"] == "ready");
    let before = connections().await?;
    ensure!(before["connections"][0]["sessionId"] == id);
    let identity = json!({"id":id,"ownerGeneration":first["ownerGeneration"]});
    let catalog = console
        .action("claudeSessionSkills", identity.clone())
        .await?;
    ensure!(
        catalog["skills"]
            .as_array()
            .is_some_and(|rows| rows.len() == 1)
    );
    ensure!(catalog["skills"][0]["id"] == "bridge-sample");
    ensure!(
        console
            .action(
                "claudeSessionSkills",
                json!({"id":id,"ownerGeneration":Uuid::new_v4()})
            )
            .await
            .is_err()
    );
    let mut message = identity;
    message["operationId"] = json!(Uuid::new_v4());
    message["text"] = json!("CLAUDE_HTTP_SEND");
    message["plugins"] = json!(["private-sample"]);
    ensure!(console.action("claudeSessionSend", message.clone()).await?["status"] == "rejected");
    message["plugins"] = json!(["bridge-sample"]);
    ensure!(
        console
            .action("claudeSessionSend", message.clone())
            .await
            .is_err()
    );
    message["operationId"] = json!(Uuid::new_v4());
    let send = console.action("claudeSessionSend", message.clone()).await?;
    ensure!(send["status"] == "accepted");
    ensure!(console.action("claudeSessionSend", message).await?["replayed"] == true);
    tokio::time::timeout(Duration::from_secs(20), async {
        while !root.join("submitted").exists() {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .context("native model request missing")?;
    let select = |mode: &str, list: &Value| json!({"id":Uuid::new_v4(), "mode":mode, "connections":[list["connections"][0]["key"]]});
    let release = |input: Value| console.action("claudeSessionRelease", input);
    ensure!(release(select("stop", &before)).await.is_err());
    let current = connections().await?;
    let wait = select("wait", &current);
    let stop = select("stop", &current);
    let status = async |input: &Value| -> Result<String> {
        let list = connections().await?;
        let row = list["operations"]
            .as_array()
            .context("missing operations")?
            .iter()
            .find(|row| row["id"] == input["id"])
            .context("missing operation")?;
        Ok(row["results"][0]["status"]
            .as_str()
            .context("missing status")?
            .to_owned())
    };
    let settled = async |input: &Value| -> Result<()> {
        tokio::time::timeout(Duration::from_secs(30), async {
            loop {
                let state = status(input).await?;
                if !matches!(state.as_str(), "waiting" | "releasing") {
                    ensure!(state == "released", "unconfirmed release: {state}");
                    return Ok(());
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        })
        .await
        .context("release timed out")?
    };
    release(wait.clone()).await?;
    tokio::time::sleep(Duration::from_millis(1200)).await;
    ensure!(status(&wait).await? == "waiting");
    tokio::try_join!(release(stop.clone()), release(stop.clone()))?;
    settled(&stop).await?;
    ensure!(status(&wait).await? == "superseded");
    ensure!(connections().await?["connections"] == json!([]));
    let next = resume().await?;
    ensure!(next["status"] == "ready" && next["ownerGeneration"] != first["ownerGeneration"]);
    ensure!(release(stop).await?["results"][0]["status"] == "released");
    let new_owner = connections().await?;
    ensure!(new_owner["connections"][0]["key"] != current["connections"][0]["key"]);
    let idle = select("wait", &new_owner);
    release(idle.clone()).await?;
    settled(&idle).await?;
    ensure!(connections().await?["connections"] == json!([]));
    Ok(())
}
