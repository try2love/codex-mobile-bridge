use anyhow::{Context, Result, ensure};
use axum::{Json, Router, routing::post};
use bridge_gateway::{AuthDevicesCommand, RunningGateway};
use bridge_providers::notifications::{read_json, save_settings};
use bridge_storage::{Directory, Profile};
use reqwest::{Client, StatusCode};
use serde_json::{Value, json};
use std::time::Duration;
use tokio::sync::mpsc;

#[tokio::test]
#[ignore = "requires a usable private LAN interface"]
async fn system_notifications_use_bound_tls_entries_and_committed_password_blocks() -> Result<()> {
    let interface = bridge_gateway::lan_interfaces()?
        .into_iter()
        .next()
        .context("private LAN interface required")?;
    let temp = tempfile::tempdir()?;
    let directory = Directory::open(temp.path().join("profile"))?;
    let home = temp.path().join("codex");
    std::fs::create_dir(&home)?;
    let password = bridge_storage::secret();
    let mut profile = Profile::new(home, 0, &password)?;
    profile.lan = true;
    profile.lan_interfaces = Some(vec![interface.id]);
    directory.save(&profile)?;

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let destination = format!("http://{}", listener.local_addr()?);
    let (tx, mut rx) = mpsc::unbounded_channel::<Value>();
    let receiver = tokio::spawn(async move {
        axum::serve(
            listener,
            Router::new().route(
                "/",
                post(move |Json(value): Json<Value>| {
                    let tx = tx.clone();
                    async move {
                        let _ = tx.send(value);
                        StatusCode::OK
                    }
                }),
            ),
        )
        .await
    });
    // The only outbound destination is this isolated local receiver.
    save_settings(
        directory.root(),
        &json!({"enabled":true,"server":destination,
        "topic":"fixture","token":"private-native-notification-token","addressName":"原生隔离网关"}),
    )?;
    let gateway = RunningGateway::start(&directory).await?;
    let status = gateway.status();
    let origin = status["url"].as_str().context("loopback origin missing")?;
    let public = status["urls"]
        .as_array()
        .context("bound entries missing")?
        .iter()
        .filter_map(Value::as_str)
        .find(|url| url.starts_with("https://"))
        .context("TLS entry missing")?;
    ensure!(
        public.contains(&interface.id.to_string()),
        "bound interface mismatch"
    );
    let started = tokio::time::timeout(Duration::from_secs(8), rx.recv())
        .await?
        .context("startup notification missing")?;
    ensure!(
        started["click"] == public,
        "notification does not use the effective TLS entry"
    );
    ensure!(
        started["message"]
            .as_str()
            .is_some_and(|body| body.contains(public) && !body.contains("127.0.0.1")),
        "invalid entry body"
    );

    let client = Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(5))
        .build()?;
    let post_login = |password: &str| {
        client
            .post(format!("{origin}/api/login"))
            .header("origin", origin)
            .json(&json!({"username":"admin","password":password}))
    };
    let login = post_login(&password).send().await?.error_for_status()?;
    let cookie = login.headers()["set-cookie"]
        .to_str()?
        .split(';')
        .next()
        .unwrap()
        .to_owned();
    for _ in 0..5 {
        ensure!(
            !post_login("wrong-password")
                .send()
                .await?
                .status()
                .is_success(),
            "bad password accepted"
        );
    }
    let blocked = tokio::time::timeout(Duration::from_secs(8), rx.recv())
        .await?
        .context("security notification missing")?;
    ensure!(
        blocked["message"]
            .as_str()
            .is_some_and(|body| body.contains("127.0.0.1") && body.contains("5 次")),
        "invalid security body"
    );
    ensure!(
        blocked.get("click").is_none(),
        "security event carries an entry link"
    );
    let devices = gateway.auth_devices(AuthDevicesCommand::List)?;
    ensure!(
        devices["autoBlocks"]
            .as_array()
            .is_some_and(|rows| rows.len() == 1),
        "block not committed"
    );
    ensure!(
        devices["sessions"] == json!([]),
        "sessions from the blocked IP survived"
    );
    ensure!(
        client
            .get(format!("{origin}/api/sessions"))
            .header("cookie", &cookie)
            .send()
            .await?
            .status()
            == StatusCode::FORBIDDEN,
        "blocked login retained access"
    );
    gateway.auth_devices(AuthDevicesCommand::Unblock {
        ip: "127.0.0.1".parse()?,
    })?;
    ensure!(
        client
            .get(format!("{origin}/api/sessions"))
            .header("cookie", &cookie)
            .send()
            .await?
            .status()
            == StatusCode::UNAUTHORIZED,
        "unblock restored a revoked session"
    );
    ensure!(
        tokio::time::timeout(Duration::from_secs(4), rx.recv())
            .await
            .is_err(),
        "duplicate or stale notification"
    );
    let ledger = read_json(
        &directory.root().join("notification-delivery.json"),
        json!({}),
    )?;
    ensure!(
        ledger
            .as_object()
            .is_some_and(|records| records.len() == 2
                && records.values().all(|row| row["delivered"] == true)),
        "delivery receipt missing"
    );
    let serialized = ledger.to_string();
    ensure!(
        !serialized.contains("private-native-notification-token")
            && !serialized.contains("127.0.0.1")
            && !serialized.contains(&interface.id.to_string()),
        "sensitive source data in delivery ledger"
    );
    gateway.stop().await?;
    receiver.abort();
    println!(
        "effective TLS entry, current instance, committed block, revocation, deduplication, secret-free receipts and shutdown verified"
    );
    Ok(())
}
