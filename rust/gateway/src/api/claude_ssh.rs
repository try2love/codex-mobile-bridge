//! The web client names a registry entry, never an SSH alias, directory or command.
use super::{Gateway, codex_enabled, error, pins};
use axum::{http::StatusCode, response::Response};
use bridge_codex::ManagedSshHost;
use bridge_domain::claude::{ClaudePage, ClaudeRead, ClaudeSession};
use serde_json::{Value, json};
use std::time::Duration;

#[derive(PartialEq)]
pub(super) struct Target {
    host: ManagedSshHost,
    scope: String,
}

async fn targets(service: &Gateway) -> Vec<Target> {
    if !codex_enabled(service)
        || service
            .remote_library_factory
            .as_ref()
            .and_then(|f| f.helper_digest())
            .is_none()
    {
        return Vec::new();
    }
    let Ok(hosts) = service.codex.remote_hosts().await else {
        return Vec::new();
    };
    if hosts.is_empty() || hosts.len() > 64 {
        return Vec::new();
    }
    let Ok(home) = tokio::fs::canonicalize(&service.profile.codex_home).await else {
        return Vec::new();
    };
    hosts
        .into_iter()
        .filter(|host| host.host_id != "local" && !host.host_id.starts_with("wsl:"))
        .filter_map(|host| {
            let scope =
                bridge_providers::claude_ssh_scope(&home, &host.host_id, &host.alias).ok()?;
            Some(Target { host, scope })
        })
        .collect()
}

pub(super) async fn available(service: &Gateway) -> bool {
    !targets(service).await.is_empty()
}

pub(super) async fn hosts(service: &Gateway) -> Vec<Value> {
    targets(service)
        .await
        .into_iter()
        .map(|target| json!({"hostId":target.host.host_id,"displayName":target.host.display_name}))
        .collect()
}

fn unavailable() -> Response {
    error(
        StatusCode::SERVICE_UNAVAILABLE,
        "暂时无法读取 SSH 主机上的 Claude 历史",
    )
}

impl Target {
    pub(super) fn display_scope(&self) -> String {
        pins::scope(pins::Provider::Claude, ("ssh", &self.scope))
    }

    pub(super) async fn for_session(service: &Gateway, id: &str) -> Option<Self> {
        let (scope, _) = id.strip_prefix("claude:remote-")?.split_once('-')?;
        targets(service)
            .await
            .into_iter()
            .find(|entry| entry.scope == scope)
    }

    pub(super) fn session(&self, session: &ClaudeSession) -> Value {
        let mut value = json!(session);
        value["host"] = json!(self.host.host_id);
        value["hostLabel"] = json!(self.host.display_name);
        value["runtime"] = json!("ssh");
        value["access"]["runtime"] = json!("ssh");
        value["capabilities"]["notifications"] = json!(false);
        value
    }

    pub(super) async fn read(
        &self,
        service: &Gateway,
        query: ClaudeRead,
    ) -> Result<ClaudePage, Response> {
        let factory = service
            .remote_library_factory
            .as_ref()
            .ok_or_else(unavailable)?;
        let _permit = service
            .remote_slots
            .try_acquire()
            .map_err(|_| unavailable())?;
        // Long polls and multi-page reads can outlive the original registration.
        if !targets(service).await.contains(self) {
            return Err(unavailable());
        }
        let page = tokio::time::timeout(
            Duration::from_secs(10),
            factory.claude_read(&self.host.alias, self.scope.clone(), query),
        )
        .await
        .map_err(|_| unavailable())?
        .map_err(|_| unavailable())?;
        if !targets(service).await.contains(self) {
            return Err(unavailable());
        }
        Ok(page)
    }
}

pub(super) async fn list(service: &Gateway, host_id: &str) -> Result<Value, Response> {
    let Some(target) = targets(service)
        .await
        .into_iter()
        .find(|entry| entry.host.host_id == host_id)
    else {
        return Err(error(StatusCode::BAD_REQUEST, "未知或已停用的 SSH 主机"));
    };
    let ClaudePage::List(page) = target.read(service, ClaudeRead::List {}).await? else {
        return Err(unavailable());
    };
    let mut rows: Vec<_> = page
        .sessions
        .iter()
        .map(|row| target.session(row))
        .collect();
    pins::decorate(service, target.display_scope(), &mut rows).await?;
    Ok(
        json!({"hostId":host_id,"sessions":rows,"connected":page.connected,"readOnly":true,
        "complete":page.complete,"hasMore":page.has_more}),
    )
}

pub(super) async fn detail(
    service: &Gateway,
    id: String,
    before: Option<String>,
    limit: usize,
) -> Result<Value, Response> {
    let Some(target) = Target::for_session(service, &id).await else {
        return Err(error(StatusCode::BAD_REQUEST, "未知或已停用的 SSH 会话"));
    };
    let ClaudePage::History {
        session,
        history,
        messages,
        turns,
    } = target
        .read(service, ClaudeRead::History { id, before, limit })
        .await?
    else {
        return Err(unavailable());
    };
    let mut row = target.session(&session);
    pins::decorate(
        service,
        target.display_scope(),
        std::slice::from_mut(&mut row),
    )
    .await?;
    Ok(
        json!({"session":row,"capabilities":row["capabilities"],"connected":true,"readOnly":true,
        "messages":messages,"turns":turns,"history":history,"notice":""}),
    )
}
