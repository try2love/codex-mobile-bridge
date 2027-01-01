//! Real VNT, Web and gateway paths. Only the account and CLI inventory are synthetic.
use super::{api_fixture, router, seed_codex_history};
use crate::cloud::{Device, fixture_connection};
use anyhow::{Context, Result, bail, ensure};
use axum::{
    Json,
    body::to_bytes,
    extract::Request,
    middleware::{Next, from_fn},
    response::{IntoResponse, Response},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    env, fs,
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};
use tokio::task::JoinSet;
use uuid::Uuid;

#[derive(Deserialize)]
struct Settings {
    origin: String,
    web_origin: String,
    devices: Vec<Device>,
}

async fn inventory(request: Request, next: Next) -> Response {
    let checked = match (request.method().as_str(), request.uri().path()) {
        ("GET", "/api/accounts") => 0,
        ("POST", "/api/accounts/details") => {
            let body = to_bytes(request.into_body(), 4096).await.unwrap();
            assert_eq!(
                serde_json::from_slice::<Value>(&body).unwrap(),
                json!({"id":"fixture-account", "section":"usage"})
            );
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_secs()
        }
        ("GET", "/api/cli-access") => return Json(json!({})).into_response(),
        _ => return next.run(request).await,
    };
    Json(json!({
        "accounts": [{
            "id": "fixture-account", "kind": "chatgpt", "name": "Fixture Codex account",
            "details": {"usage": {"status":"ready", "limits":[], "checkedAt":checked}}
        }],
        "activeId":"fixture-account", "current":{"status":"ready"}, "switch":{"phase":"idle"}
    }))
    .into_response()
}

#[tokio::test]
#[ignore = "requires the isolated account-Web server and pinned VNT fixture"]
async fn serve() -> Result<()> {
    let file = env::var_os("CMB_CLOUD_FIXTURE").context("missing fixture")?;
    let settings: Settings = serde_json::from_slice(&fs::read(file)?)?;
    ensure!(
        settings.origin == "https://127.0.0.1:18878"
            && settings.web_origin == "https://127.0.0.1:18879"
            && settings.devices.len() == 2
    );
    let ca = fs::read(env::var_os("BRIDGE_VNT_FIXTURE_CERT").context("missing fixture cert")?)?;
    let helper = env::var_os("BRIDGE_VNT_FIXTURE_HELPER").context("missing helper")?;
    let mut devices = JoinSet::new();
    for device in settings.devices {
        let cert = ca.clone();
        let helper = helper.clone();
        let mut fixture = api_fixture(None);
        Arc::get_mut(&mut fixture.service).unwrap().local_management = false;
        seed_codex_history(&fixture, Uuid::new_v4());
        let app = router(fixture.service.clone()).layer(from_fn(inventory));
        devices.spawn(async move {
            let _shutdown = fixture.service.shutdown.clone().drop_guard();
            let service = fixture.service.clone();
            let _fixture = fixture;
            fixture_connection(device, &cert, helper.into(), service, app).await
        });
    }
    let closed = tokio::task::spawn_blocking(|| std::io::stdin().read_line(&mut String::new()));
    tokio::select! {
        r=devices.join_next()=> {r.unwrap()??;bail!("gateway stopped")},
        r=closed=>{r??;}
    }
    devices.shutdown().await;
    Ok(())
}
