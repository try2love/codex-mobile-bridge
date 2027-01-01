//! Release only a subscription held by this process. The random connection key
//! survives a UI refresh but is never reused by a later resume of the same chat.
mod native;

use super::LiveCodexThread;
use crate::Codex;
use anyhow::{Result, ensure};
use bridge_app::cli_release::{ReleaseLedger, Reservation};
use bridge_domain::cli_release::{Item, Mode, Provider, Request, Scope, Status, Target};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{collections::HashMap, path::PathBuf, sync::Arc, time::Duration};
use tokio::sync::{Mutex, RwLock};
use uuid::Uuid;

pub(super) struct Subscription {
    key: Uuid,
    login: Option<String>,
}

impl Subscription {
    pub(super) fn new() -> Self {
        Self {
            key: Uuid::new_v4(),
            login: None,
        }
    }

    fn claim(&mut self, login: String, active: impl FnOnce(&str) -> bool) {
        if let Some(previous) = self.login.as_deref() {
            if previous == login || active(previous) {
                return;
            }
            self.key = Uuid::new_v4();
        }
        self.login = Some(login);
    }

    fn key_for(&self, login: Option<&str>) -> Option<Uuid> {
        (self.login.as_deref() == login).then_some(self.key)
    }
}

impl LiveCodexThread {
    /// Called under the resume gate only after an explicit, verified reconnect.
    /// Sharing a live view never transfers a valid login's release rights.
    pub fn claim_release(&self, login: String, active: impl FnOnce(&str) -> bool) {
        self.subscription.lock().unwrap().claim(login, active);
    }
}

pub struct Connections {
    pub home: PathBuf,
    pub login: Option<String>,
    pub instance: Uuid,
    pub sessions: Arc<RwLock<HashMap<Uuid, Arc<LiveCodexThread>>>>,
    pub ledger: Arc<dyn ReleaseLedger>,
    pub gate: Arc<Mutex<()>>,
    pub authorized: Box<dyn Fn() -> bool + Send + Sync>,
    pub invalidate: Box<dyn Fn(Uuid) + Send + Sync>,
}

impl Connections {
    fn scope(&self) -> Scope {
        let mut profile = Sha256::new();
        if let Some(login) = &self.login {
            profile.update(b"codex-local-release\0");
            profile.update(login);
            profile.update([0]);
        }
        profile.update(self.home.as_os_str().as_encoded_bytes());
        Scope {
            provider: Provider::Codex,
            profile: profile.finalize().into(),
            instance: self.instance,
        }
    }

    async fn current(&self) -> Result<Vec<Target>> {
        let sessions = self.sessions.read().await;
        sessions
            .values()
            .filter(|live| live.client.is_connected())
            .filter_map(|live| live.release_target(self.login.as_deref()).transpose())
            .collect()
    }

    pub async fn snapshot(&self) -> Result<Value> {
        ensure!((self.authorized)(), "CLI 连接管理不可用");
        let current = self.current().await?;
        let mut titles = HashMap::new();
        if !current.is_empty() {
            let ids = current.iter().take(500).map(|t| t.thread).collect();
            let sessions = Codex::new(self.home.clone())
                .activity_sessions(ids)
                .await
                .unwrap_or_default();
            for session in sessions {
                titles.insert(session.id, session.title);
            }
        }
        let rows: Vec<_> = current
            .iter()
            .map(|target| {
                let mut row = connection(*target);
                row["title"] = json!(titles.get(&target.thread));
                row
            })
            .collect();
        let scope = self.scope();
        let ledger = self.ledger.clone();
        let history = tokio::task::spawn_blocking(move || ledger.history(scope)).await??;
        ensure!((self.authorized)(), "CLI 连接管理不可用");
        let operations: Vec<_> = history
            .chunk_by(|a, b| a.request == b.request)
            .map(operation)
            .collect();
        Ok(json!({"connections":rows,"operations":operations}))
    }

    pub async fn submit(self, request: Request) -> Result<Value> {
        ensure!((self.authorized)(), "CLI 连接管理不可用");
        let current = self.current().await?;
        let scope = self.scope();
        let ledger = self.ledger.clone();
        let reservation =
            tokio::task::spawn_blocking(move || ledger.reserve_release(scope, &request, &current))
                .await??;
        let items = match reservation {
            Reservation::Existing(items) => return Ok(operation(&items)),
            Reservation::New(items) => items,
        };
        let manager = Arc::new(self);
        for &item in &items {
            let worker = manager.clone();
            tokio::spawn(async move { worker.run(item).await });
        }
        Ok(operation(&items))
    }

    async fn transition(&self, item: Item, status: Status) -> Result<bool> {
        let ledger = self.ledger.clone();
        let scope = self.scope();
        tokio::task::spawn_blocking(move || ledger.transition(scope, item, status)).await?
    }

    async fn run(&self, mut item: Item) {
        let status = if let Some((_, previous)) = item.observes {
            let _gate = self.gate.lock().await;
            if (self.authorized)() {
                native::check(&self.home, item.target, previous)
                    .await
                    .unwrap_or(Status::Unknown)
            } else {
                Status::Failed
            }
        } else {
            loop {
                match self.attempt(&mut item).await {
                    Ok(Some(status)) => break status,
                    Ok(None) => tokio::time::sleep(Duration::from_secs(2)).await,
                    Err(_) if item.status == Status::Releasing => break Status::Unknown,
                    Err(_) => break Status::Failed,
                }
            }
        };
        // A newer stop may have superseded a waiting operation. Never replace it.
        let _ = self.transition(item, status).await;
    }

    async fn attempt(&self, item: &mut Item) -> Result<Option<Status>> {
        let _gate = self.gate.lock().await;
        ensure!((self.authorized)(), "CLI 连接管理不可用");
        let id = item.target.thread;
        let live = self.sessions.read().await.get(&id).cloned();
        let Some(live) = live else {
            return Ok(Some(Status::Failed));
        };
        ensure!(
            live.release_target(self.login.as_deref())? == Some(item.target),
            "原 CLI 连接已变化"
        );
        let _operation = live.operation.lock().await;
        let state = live.release_state().await?;
        if state.busy() && item.mode == Mode::Wait {
            return Ok(None);
        }
        ensure!((self.authorized)(), "CLI 连接管理不可用");
        if !self.transition(*item, Status::Releasing).await? {
            return Ok(Some(Status::Superseded));
        }
        item.status = Status::Releasing;
        if state.busy() {
            live.stop_release_tasks(state, &self.authorized).await?;
        }
        let status = live.unsubscribe(&self.authorized).await?;
        // Even an indeterminate unsubscribe invalidates this local proxy. An
        // unrelated owner or an explicitly rejoined connection must survive.
        live.close().await;
        let mut sessions = self.sessions.write().await;
        if sessions
            .get(&id)
            .is_some_and(|other| Arc::ptr_eq(other, &live))
        {
            sessions.remove(&id);
        }
        drop(sessions);
        (self.invalidate)(id);
        Ok(Some(status))
    }
}

fn connection(target: Target) -> Value {
    json!({"key":target.key, "sessionId":target.thread, "provider":"codex", "host":"local"})
}

fn operation(items: &[Item]) -> Value {
    let rows: Vec<_> = items
        .iter()
        .map(|item| {
            let mut row = connection(item.target);
            row["status"] = json!(item.status);
            if let Some((id, _)) = item.observes {
                row["operationId"] = json!(id);
            }
            row
        })
        .collect();
    json!({"id":items[0].request, "mode":items[0].mode, "results":rows})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_follows_the_explicit_login_and_rotates_on_handoff() {
        let mut subscription = Subscription::new();
        assert!(subscription.key_for(None).is_some());
        assert_eq!(subscription.key_for(Some("first")), None);
        subscription.claim("first".into(), |_| unreachable!());
        let key = subscription.key_for(Some("first")).unwrap();
        subscription.claim("first".into(), |_| unreachable!());
        subscription.claim("second".into(), |owner| owner == "first");
        assert_eq!(subscription.key_for(None), None);
        assert_eq!(subscription.key_for(Some("second")), None);
        assert_eq!(subscription.key_for(Some("first")), Some(key));

        subscription.claim("second".into(), |_| false);
        assert_eq!(subscription.key_for(Some("first")), None);
        assert_ne!(subscription.key_for(Some("second")).unwrap(), key);
    }
}
