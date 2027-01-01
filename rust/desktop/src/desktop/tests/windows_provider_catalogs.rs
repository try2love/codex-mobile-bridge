//! Exercise the original account commands with a Hosted App and a separate CLI daemon.
use super::*;
use crate::verified_path::read_verified_file;
use std::{env, fs, os::windows::process::CommandExt, process::Command};

mod claude_release;
mod continuation;
mod questions;

struct Fixture {
    root: tempfile::TempDir,
    executable: PathBuf,
}

impl Fixture {
    fn loopback(base: &str, catalog: Option<Value>) -> Result<Self> {
        let root = tempfile::Builder::new().prefix("cmb-").tempdir()?;
        let mut config = String::new();
        if let Some(models) = catalog {
            let path = root.path().join("models.json");
            fs::write(&path, serde_json::to_vec(&models)?)?;
            config.push_str(&format!("model_catalog_json = {}\n", json!(path)));
        }
        config.push_str(&format!(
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
        ));
        fs::write(root.path().join("config.toml"), config)?;
        fs::write(
            root.path().join("auth.json"),
            br#"{"auth_mode":"apikey","OPENAI_API_KEY":"test-only-loopback"}"#,
        )?;
        Self::prepare(root)
    }

    fn prepare(root: tempfile::TempDir) -> Result<Self> {
        let runtime = LocalRuntime::discover(root.path())?;
        let fixture = Self {
            root,
            executable: runtime.executable().to_owned(),
        };
        // Let the native CLI initialize the private directory and its ACL in
        // the empty home. The independent updater otherwise outlives stop.
        fixture.control("stop")?;
        fs::write(
            fixture.root.path().join("app-server-daemon/settings.json"),
            br#"{"remoteControlEnabled":false,"updater":{"autoUpdateEnabled":false}}"#,
        )?;
        Ok(fixture)
    }

    fn control(&self, action: &str) -> Result<()> {
        control_daemon(self.root.path(), &self.executable, action)
    }
}

pub(in crate::desktop) fn control_daemon(
    home: &Path,
    executable: &Path,
    action: &str,
) -> Result<()> {
    let mut command = Command::new(executable);
    command
        .creation_flags(0x0800_0000)
        .env_clear()
        .current_dir(home)
        .env("CODEX_HOME", home)
        // The native plugin sync can outlive daemon stop and hold the
        // temporary home open. Catalog reads need only local files.
        .env("GIT_ALLOW_PROTOCOL", "file")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("HTTP_PROXY", "http://127.0.0.1:1")
        .env("HTTPS_PROXY", "http://127.0.0.1:1")
        .env("NO_PROXY", "127.0.0.1,localhost")
        .args(["app-server", "daemon", action]);
    for name in [
        "SYSTEMROOT",
        "WINDIR",
        "PATH",
        "TEMP",
        "TMP",
        "USERPROFILE",
        "LOCALAPPDATA",
        "APPDATA",
    ] {
        if let Some(value) = env::var_os(name) {
            command.env(name, value);
        }
    }
    let result = command.output()?;
    if !result.status.success() {
        let stderr = String::from_utf8_lossy(&result.stderr);
        if stderr.contains("no complete local package") {
            anyhow::bail!("the isolated daemon requires a packaged Codex CLI on PATH");
        }
        if stderr.contains("prevents background processes") {
            anyhow::bail!("run the compiled test executable directly, outside cargo test");
        }
        if stderr.contains("os error 10022") {
            anyhow::bail!("isolated daemon socket unavailable, check the temporary path length");
        }
    }
    ensure!(
        result.status.success(),
        "isolated Codex daemon {action} failed ({})",
        result.status
    );
    Ok(())
}

async fn seed_cli_project(console: &Console, root: &Path) -> Result<Uuid> {
    let cwd = root.join("项目 CLI");
    fs::create_dir(&cwd)?;
    let cwd = cwd.canonicalize()?;
    let mut session = console.codex_creator(Source::Cli).await?;
    let started = session
        .request(
            "thread/start",
            json!({"cwd":cwd,"threadSource":"cli","ephemeral":false,"historyMode":"paginated"}),
        )
        .await
        .map_err(|_| anyhow::anyhow!("cannot seed CLI history"))?;
    let thread = EmptyThread {
        id: serde_json::from_value(started["thread"]["id"].clone())?,
        cwd: &cwd,
        title: "Seed",
        project: None,
        directory_identity: None,
    };
    let saved = thread.finish(&mut session, true).await;
    session.connection.client.close().await;
    thread.verify_index(root, Source::Cli, &saved?).await?;
    Ok(thread.id)
}

async fn check_cli_creation(console: &Console, provider: &str) -> Result<()> {
    let action = "codexCliCreation";
    let projects = console
        .action(action, json!({"operation":"projects"}))
        .await?;
    let project = &projects["projects"][0];
    ensure!(
        projects["projects"].as_array().map(Vec::len) == Some(1) && project["name"] == "项目 CLI",
        "expected only the CLI project"
    );
    let picker = console
        .action(
            action,
            json!({"operation":"models","project":project["key"]}),
        )
        .await?;
    let selected = picker["models"]
        .as_array()
        .and_then(|rows| rows.last())
        .context("empty CLI picker")?;
    let mut selection =
        json!({"model":selected["id"],"modelCatalogIdentity":picker["cache"]["identity"]});
    if let Some(effort) = selected["efforts"]
        .as_array()
        .and_then(|values| values.last())
    {
        selection["effort"] = effort.clone();
    }
    let mut input = json!({"operation":"create","project":project["key"],"title":"CLI 新建","request":Uuid::new_v4(),"selection":selection});
    let mut stale = input.clone();
    stale["selection"]["modelCatalogIdentity"] = json!("0".repeat(64));
    ensure!(console.action(action, stale).await.is_err());
    let created = console.action(action, input.clone()).await?;
    ensure!(created["provider"] == provider && created["replayed"] == false);
    let receipt = console.action(action, input.clone()).await?;
    ensure!(receipt["replayed"] == true && receipt["thread"] == created["thread"]);
    input["title"] = json!("Changed");
    ensure!(console.action(action, input).await.is_err());
    let history = console
        .action("codexHistory", json!({"thread":created["thread"]}))
        .await?;
    ensure!(history["rows"] == json!([]) && history["session"]["id"] == created["thread"]);
    Ok(())
}

async fn check_account(root: &Path, provider: &str, expected: &[&str]) -> Result<()> {
    let console = Console::new(Directory::open(root.join("bridge"))?, root.to_owned())?;
    // A running CLI with the same home must never stand in for the App.
    ensure!(
        console
            .action("codexSessionCreationModels", Value::Null)
            .await
            .is_err()
    );
    ensure!(
        console
            .action("codexSessionCreate", json!({"id":Uuid::new_v4()}))
            .await
            .is_err()
    );
    if provider == "magpie" {
        seed_cli_project(&console, root).await?;
    }
    let mut app = hosted_codex::fixture_app(root)?
        .env("CMB_HOSTED_CREATION_FIXTURE", "1")
        .spawn()?;
    hosted_codex::wait(&root.join("bridge-rust-hosted/active.json")).await?;
    let preflight = console.action("codexPreflight", Value::Null).await?;
    ensure!(
        preflight["status"] == "ready" && preflight["ownerVerified"] == true,
        "native owner verification failed"
    );
    let snapshot = console
        .action("accounts", json!({"action":"list","entry":"desktop"}))
        .await?;
    ensure!(
        snapshot["current"]["provider"] == provider,
        "unexpected active provider"
    );
    let id = snapshot["activeId"]
        .as_str()
        .context("missing active account")?;
    let result = console
        .action(
            "accounts",
            json!({
                "action":"details", "entry":"desktop", "section":"models", "id":id, "refresh":true
            }),
        )
        .await?;
    let account = result["accounts"]
        .as_array()
        .and_then(|rows| rows.iter().find(|row| row["id"] == id))
        .context("missing account row")?;
    let details = &account["details"]["models"];
    ensure!(
        details["status"] == "ready" && details["error"].is_null(),
        "model details failed"
    );
    let source = if provider == "magpie" {
        "magpie"
    } else {
        "codex"
    };
    ensure!(details["modelSource"] == source, "wrong model source");
    let models = details["models"].as_array().context("missing model list")?;
    ensure!(
        models.len() == expected.len()
            && expected
                .iter()
                .all(|id| models.iter().any(|m| m["id"] == *id)),
        "native catalog mismatch, {} expected, {} received",
        expected.len(),
        models.len()
    );
    for field in [
        "base_instructions",
        "http_headers",
        "base_url",
        "apiKey",
        "127.0.0.1:1",
    ] {
        ensure!(
            !result.to_string().contains(field),
            "unexpected configuration field in account response"
        );
    }
    let picker = console
        .action("codexSessionCreationModels", Value::Null)
        .await?;
    let selected = picker["models"]
        .as_array()
        .and_then(|rows| rows.last())
        .context("empty picker")?;
    ensure!(
        picker["modelSource"] == source && selected["id"].is_string(),
        "wrong picker source"
    );
    let mut request = json!({
        "id":Uuid::new_v4(), "model":selected["id"], "modelCatalogIdentity":picker["cache"]["identity"]
    });
    if let Some(effort) = selected["efforts"]
        .as_array()
        .and_then(|levels| levels.last())
    {
        request["effort"] = effort.clone();
    }
    let mut stale = request.clone();
    stale["modelCatalogIdentity"] = json!("stale");
    ensure!(console.action("codexSessionCreate", stale).await.is_err());
    let created = console
        .action("codexSessionCreate", request.clone())
        .await?;
    ensure!(created["provider"] == provider && created["replayed"] == false);
    if provider != "magpie" {
        seed_cli_project(&console, root).await?;
    }
    check_cli_creation(&console, provider).await?;
    let sessions = console.action("codexSessions", json!({})).await?;
    let rows = sessions["sessions"]
        .as_array()
        .context("session index missing")?;
    ensure!(
        rows.len() == 3 && rows.iter().filter(|row| row["source"] == "cli").count() == 2,
        "unexpected thread count after disconnect"
    );
    let app_row = rows
        .iter()
        .find(|row| row["id"] == created["thread"])
        .context("App thread missing after disconnect")?;
    ensure!(
        app_row["source"] == "desktop" && app_row["model_provider"] == provider,
        "saved source changed"
    );
    let history = console
        .action("codexHistory", json!({"thread":created["thread"]}))
        .await?;
    ensure!(
        history["rows"].as_array().is_some_and(Vec::is_empty),
        "expected empty saved history"
    );
    let receipt = console.action("codexSessionCreate", request).await?;
    ensure!(receipt["replayed"] == true && receipt["thread"] == created["thread"]);
    fs::write(
        root.join("created-thread.tmp"),
        created["thread"].as_str().context("thread missing")?,
    )?;
    fs::rename(root.join("created-thread.tmp"), root.join("created-thread"))?;
    ensure!(
        tokio::time::timeout(Duration::from_secs(25), app.wait())
            .await??
            .success(),
        "App did not confirm creation"
    );
    ensure!(
        console
            .action("codexSessionCreationModels", Value::Null)
            .await
            .is_err()
    );
    ensure!(
        console
            .action("codexSessionCreate", json!({"id":Uuid::new_v4()}))
            .await
            .is_err()
    );
    let cli = console.codex_creator(Source::Cli).await?;
    cli.connection.client.close().await;
    eprintln!(
        "{provider} verified native owner, App and CLI model selection, empty threads and receipts, {} expected models, {} returned",
        expected.len(),
        models.len()
    );
    Ok(())
}

#[tokio::test]
#[ignore = "requires CMB_TEST_CODEX, CMB_TEST_HOSTED_APP, CMB_TEST_HOSTED_ADAPTER and CMB_TEST_PROVIDER_CATALOGS"]
async fn isolated_windows_provider_catalogs_through_account_commands() -> Result<()> {
    let catalogs = PathBuf::from(
        env::var_os("CMB_TEST_PROVIDER_CATALOGS").context("missing catalog directory")?,
    );
    for (provider, file) in [
        ("cc-switch", "cc-switch-model-catalog.json"),
        ("magpie", "magpie-models.json"),
    ] {
        let bytes = read_verified_file(&catalogs.join(file), None, 8 * 1024 * 1024, "模型目录")?
            .context("missing catalog")?;
        let document: Value = serde_json::from_slice(&bytes)?;
        let expected: Vec<_> = document["models"]
            .as_array()
            .context("missing models")?
            .iter()
            .filter(|row| row["visibility"] != "hide" && row["hidden"] != true)
            .filter_map(|row| row["slug"].as_str())
            .collect();
        ensure!(!expected.is_empty(), "empty fixture");
        let root = tempfile::Builder::new().prefix("cmb-").tempdir()?;
        let path = root.path().join(file);
        fs::write(&path, &bytes)?;
        let path = serde_json::to_string(&path)?;
        let config = format!(
            r#"model_provider = "{provider}"
model_catalog_json = {path}
check_for_update_on_startup = false
[analytics]
enabled = false
[model_providers.{provider}]
name = "Isolated catalog"
base_url = "http://127.0.0.1:1/v1"
wire_api = "responses"
"#
        );
        fs::write(root.path().join("config.toml"), &config)?;
        let fixture = Fixture::prepare(root)?;
        let checked = async {
            fixture.control("start")?;
            check_account(fixture.root.path(), provider, &expected).await
        }
        .await;
        let stopped = fixture.control("stop");
        checked?;
        stopped?;
        ensure!(fs::read(fixture.root.path().join(file))? == bytes);
        ensure!(fs::read_to_string(fixture.root.path().join("config.toml"))? == config);
        ensure!(!fixture.root.path().join("auth.json").exists());
        // A successful native stop can precede the release of the final file
        // handle. Only retry cleanup of this test's own temporary directory.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            match fs::remove_dir_all(fixture.root.path()) {
                Ok(()) => break,
                Err(e)
                    if matches!(e.raw_os_error(), Some(5 | 32 | 145))
                        && std::time::Instant::now() < deadline =>
                {
                    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                }
                Err(e) => return Err(e).context("isolated daemon home is still in use"),
            }
        }
    }
    Ok(())
}
