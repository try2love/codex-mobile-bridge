//! Exercise the production router on separate origins. Only the settings and
//! invalidation source are shared. Each listener issues its own synthetic login.
use super::{ApiFixture, api_fixture_in, router};
use anyhow::{Context, Result, ensure};
use axum::{
    extract::Request,
    http::StatusCode,
    middleware::{self, Next},
    response::{IntoResponse, Response},
};
use serde_json::{Value, json};
use std::{
    io::Write,
    net::{Ipv4Addr, SocketAddr},
    path::Path,
    sync::Arc,
};
use tokio::{net::TcpListener, task::JoinSet};

async fn limit_routes(req: Request, next: Next) -> Response {
    let path = req.uri().path();
    if path.starts_with("/api/")
        && !matches!(
            path,
            "/api/auth" | "/api/updates" | "/api/display-preferences"
        )
    {
        return StatusCode::NOT_FOUND.into_response();
    }
    next.run(req).await
}

async fn listen(
    fixture: &mut ApiFixture,
    servers: &mut JoinSet<std::io::Result<()>>,
) -> Result<Value> {
    let socket = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
    let origin = format!("http://{}", socket.local_addr()?);
    let service = Arc::get_mut(&mut fixture.service).context("Browser listener already active")?;
    service.origin = origin.clone();
    service.local_management = false;
    let (name, value) = fixture
        .cookie
        .split_once('=')
        .context("Missing fixture session")?;
    let entry = json!({"origin":origin,"gatewayId":service.display_id,"cookie":{"name":name,"value":value},"csrf":fixture.csrf});
    let routes = router(fixture.service.clone()).layer(middleware::from_fn(limit_routes));
    servers.spawn(async move {
        axum::serve(
            socket,
            routes.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await
    });
    Ok(entry)
}

fn isolated(root: &Path) -> Result<ApiFixture> {
    Ok(api_fixture_in(
        tempfile::Builder::new()
            .prefix("display-browser-")
            .tempdir_in(root)?,
        None,
    ))
}

#[tokio::test]
#[ignore = "Playwright owns the three loopback listeners and closes stdin on teardown"]
async fn serve() -> Result<()> {
    ensure!(
        std::env::var("CMB_BROWSER_FIXTURE").as_deref() == Ok("display-preferences"),
        "Launch from the browser fixture driver"
    );
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .unwrap()
        .join(".tmp");
    std::fs::create_dir_all(&root)?;
    let mut direct = isolated(&root)?;
    let mut cloud = isolated(&root)?;
    let mut other = isolated(&root)?;
    let secondary = Arc::get_mut(&mut cloud.service).unwrap();
    secondary.display_id.clone_from(&direct.service.display_id);
    secondary.display = direct.service.display.clone();
    secondary.updates = direct.service.updates.clone();
    let mut listeners = JoinSet::new();
    let entries = json!({
        "direct":listen(&mut direct,&mut listeners).await?,
        "cloud":listen(&mut cloud,&mut listeners).await?,
        "other":listen(&mut other,&mut listeners).await?
    });
    println!("CMB_DISPLAY_READY {entries}");
    std::io::stdout().flush()?;
    let closed = tokio::task::spawn_blocking(|| std::io::stdin().read_line(&mut String::new()));
    tokio::select! {
        result = closed => { result??; },
        _ = listeners.join_next() => anyhow::bail!("Display fixture listener stopped unexpectedly"),
    }
    for fixture in [&direct, &cloud, &other] {
        fixture.service.shutdown.cancel();
    }
    listeners.shutdown().await;
    Ok(())
}
