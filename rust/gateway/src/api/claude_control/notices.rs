//! Notification metadata comes only from an explicitly joined local runtime.
//! Neither the native request ID nor its tool input leaves that runtime's scope.
use super::{Owner, Shared, Status, allowed, digest};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};
use uuid::Uuid;

pub(crate) struct Pending {
    pub session: String,
    pub source: String,
    pub ids: Vec<String>,
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Source {
    pub identity: String,
    pub requests: HashSet<String>,
}

pub(crate) type Sources = HashMap<String, Source>;

fn request_id(source: &str, request: Uuid) -> String {
    hex::encode(digest((source, request)))
}

fn source(service: &Shared, owner: &Owner) -> String {
    hex::encode(digest((
        service.instance,
        &owner.login,
        owner.scope,
        owner.runtime.owner_generation(),
    )))
}

fn authorized(service: &Shared, owner: &Owner) -> bool {
    allowed(service, &owner.login) && owner.runtime.status() == Status::ApprovalRequired
}

pub(crate) async fn sources(service: &Shared) -> Sources {
    service
        .claude_controls
        .sessions
        .read()
        .await
        .iter()
        .filter(|(_, owner)| authorized(service, owner))
        .filter_map(|(native, owner)| {
            let identity = source(service, owner);
            let requests: HashSet<_> = owner
                .runtime
                .notification_request_ids()
                .into_iter()
                .map(|id| request_id(&identity, id))
                .collect();
            if requests.is_empty() {
                return None;
            }
            Some((
                service.claude.session_id(*native)?,
                Source { identity, requests },
            ))
        })
        .collect()
}

pub(crate) async fn pending(service: &Shared, native: Uuid, generation: Uuid) -> Option<Pending> {
    let owner = service
        .claude_controls
        .sessions
        .read()
        .await
        .get(&native)
        .filter(|owner| {
            owner.runtime.owner_generation() == generation && authorized(service, owner)
        })
        .cloned()?;
    let session = service.claude.session_id(native)?;
    let store = service.claude.clone();
    let id = session.clone();
    let snapshot = tokio::task::spawn_blocking(move || store.control_snapshot(&id))
        .await
        .ok()?
        .ok()?;
    if snapshot.scope != owner.scope {
        return None;
    }
    // This command only snapshots pending requests and rechecks the native
    // process, executable, profile and working directory. It writes no frame.
    let approvals =
        tokio::time::timeout(Duration::from_secs(1), owner.runtime.approvals(generation))
            .await
            .ok()?
            .ok()?;
    let current = service.claude_controls.sessions.read().await;
    let current = current.get(&native)?;
    if !Arc::ptr_eq(&current.runtime, &owner.runtime)
        || current.scope != owner.scope
        || current.login != owner.login
        || !authorized(service, current)
    {
        return None;
    }
    let source = source(service, &owner);
    let ids = approvals
        .into_iter()
        .map(|approval| request_id(&source, approval.id))
        .collect();
    Some(Pending {
        session,
        source,
        ids,
    })
}

pub(crate) async fn active(service: &Shared, session: &str, source: &str, event: &str) -> bool {
    let Some(native) = service.claude.session_uuid(session) else {
        return false;
    };
    let generation = service
        .claude_controls
        .sessions
        .read()
        .await
        .get(&native)
        .filter(|owner| authorized(service, owner) && self::source(service, owner) == source)
        .map(|owner| owner.runtime.owner_generation());
    let Some(generation) = generation else {
        return false;
    };
    pending(service, native, generation)
        .await
        .is_some_and(|pending| pending.source == source && pending.ids.iter().any(|id| id == event))
}
