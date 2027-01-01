//! Run the production catalog against a real stdio app-server, a private
//! Codex home, and two loopback-only upstream response formats.
use super::{
    CatalogRequests, ModelSource, read_active_with, read_skills_with, resolve_skills_for_send_with,
    tests::serve_api_catalog,
};
use crate::app_server_stdio::StdioAppServer;
use anyhow::{Context, Result, ensure};
use async_trait::async_trait;
use serde_json::{Value, json};
use std::{env, fs, path::PathBuf, process::Command, time::Duration};
use tokio::{sync::Mutex, time::timeout};

struct Fixture {
    server: Mutex<StdioAppServer>,
    endpoint: String,
}

#[async_trait]
impl CatalogRequests for Fixture {
    async fn request(&self, method: &str, params: Value) -> Result<Value> {
        ensure!(matches!(
            method,
            "config/read" | "model/list" | "skills/list"
        ));
        let result = self
            .server
            .lock()
            .await
            .request(method, params)
            .await
            .map_err(|_| anyhow::anyhow!("isolated app-server failed {method}"))?;
        if method == "config/read" {
            let config = &result["config"];
            ensure!(config["model_provider"] == "bridge_api" && config["profile"].is_null());
            ensure!(config["model_providers"]["bridge_api"]["base_url"] == self.endpoint);
        }
        Ok(result)
    }
}

#[tokio::test]
#[ignore = "set CMB_TEST_CODEX to the absolute native Codex executable"]
async fn isolated_api_catalog() -> Result<()> {
    let executable = PathBuf::from(env::var_os("CMB_TEST_CODEX").context("set CMB_TEST_CODEX")?);
    ensure!(executable.is_absolute() && executable.is_file());
    if env::var_os("CMB_CATALOG_TEST_CHILD").is_none() {
        // Isolate the runtime as well as the HTTP client. Never change the
        // environment of other tests or inherit a developer's API settings.
        let profile = tempfile::tempdir()?;
        let mut command = Command::new(env::current_exe()?);
        command.env_clear().current_dir(profile.path());
        for name in ["PATH", "SystemRoot", "WINDIR", "ComSpec", "PATHEXT"] {
            if let Some(value) = env::var_os(name) {
                command.env(name, value);
            }
        }
        for name in [
            "HOME",
            "USERPROFILE",
            "APPDATA",
            "LOCALAPPDATA",
            "TMPDIR",
            "TEMP",
            "TMP",
        ] {
            command.env(name, profile.path());
        }
        for name in [
            "HTTP_PROXY",
            "HTTPS_PROXY",
            "ALL_PROXY",
            "http_proxy",
            "https_proxy",
            "all_proxy",
        ] {
            command.env(name, "http://127.0.0.1:1");
        }
        let current = std::thread::current();
        let name = current.name().context("missing test name")?;
        let result = command
            .env("CMB_TEST_CODEX", executable)
            .env("CMB_CATALOG_TEST_CHILD", "1")
            .env("NO_PROXY", "127.0.0.1,localhost")
            .env("no_proxy", "127.0.0.1,localhost")
            .args(["--ignored", "--exact", name, "--nocapture"])
            .output()?;
        ensure!(
            result.status.success() && String::from_utf8_lossy(&result.stdout).contains("1 passed"),
            "isolated catalog smoke failed: {}",
            String::from_utf8_lossy(&result.stderr)
        );
        return Ok(());
    }
    for payload in [
        json!({"data":[{"id":"gemini-fixture"},{"id":"gemini-second"}]}),
        json!({"models":[{"slug":"gemini-fixture"},{"slug":"gemini-second"},{"slug":"hidden-fixture","visibility":"hide"}]}),
    ] {
        let home = tempfile::tempdir()?;
        let cwd = tempfile::tempdir()?;
        let skill = home.path().join("skills/cmb-catalog-check/SKILL.md");
        fs::create_dir_all(skill.parent().unwrap())?;
        fs::write(
            &skill,
            "---\nname: cmb-catalog-check\ndescription: isolated catalog check\n---\nLocal fixture only.\n",
        )?;
        let (endpoint, served) = serve_api_catalog("200 OK", serde_json::to_vec(&payload)?).await?;
        fs::write(
            home.path().join("config.toml"),
            format!(
                r#"cli_auth_credentials_store = "file"
model_provider = "bridge_api"
model = "gemini-fixture"
[model_providers.bridge_api]
name = "Fixture"
base_url = "{endpoint}"
requires_openai_auth = true
wire_api = "responses"
"#
            ),
        )?;
        fs::write(
            home.path().join("auth.json"),
            br#"{"auth_mode":"apikey","OPENAI_API_KEY":"synthetic-catalog-key"}"#,
        )?;
        let server = StdioAppServer::launch(
            &executable,
            home.path(),
            cwd.path(),
            Duration::from_secs(15),
        )
        .await
        .map_err(|_| anyhow::anyhow!("failed to initialize isolated app-server"))?;
        let fixture = Fixture {
            server: Mutex::new(server),
            endpoint,
        };
        let result = read_active_with(&fixture, cwd.path(), "bridge_api", home.path()).await;
        let listed =
            read_skills_with(&fixture, cwd.path(), "cmb-catalog-check", 0, 10, &[], true).await?;
        ensure!(listed.skills.len() == 1 && listed.skills[0].name == "cmb-catalog-check");
        let ids = std::slice::from_ref(&listed.skills[0].id);
        let selected = resolve_skills_for_send_with(&fixture, cwd.path(), ids).await?;
        ensure!(selected.len() == 1 && selected[0].path == listed.skills[0].path);
        fs::remove_file(&skill)?;
        ensure!(
            resolve_skills_for_send_with(&fixture, cwd.path(), ids)
                .await
                .is_err()
        );
        fixture
            .server
            .into_inner()
            .close()
            .await
            .map_err(|_| anyhow::anyhow!("isolated app-server did not exit cleanly"))?;
        let catalog = result?;
        ensure!(catalog.model_source == ModelSource::Api && !catalog.fast_mode.allowed);
        ensure!(
            catalog.model_error.is_none(),
            "API catalog unavailable: {:?}",
            catalog.model_error
        );
        let request = timeout(Duration::from_secs(3), served).await??;
        ensure!(request.starts_with("GET /v1/models HTTP/1.1\r\n"));
        ensure!(
            request.lines().any(
                |line| line.eq_ignore_ascii_case("authorization: Bearer synthetic-catalog-key")
            )
        );
        assert_eq!(
            catalog
                .models
                .iter()
                .map(|m| m.id.as_str())
                .collect::<Vec<_>>(),
            ["gemini-fixture", "gemini-second"]
        );
        let public = serde_json::to_string(&catalog)?;
        ensure!(!public.contains("synthetic-catalog-key") && !public.contains(&fixture.endpoint));
    }
    Ok(())
}
