//! Native events wake readers. The authenticated list remains the authority for
//! membership, missed events, reloaded endpoints and independent row versions.
use super::{Invalidation, Key, Updates, Versions};
use crate::api::deepseek::History;
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex, Weak},
    time::Duration,
};
use tokio::time::sleep;
use uuid::Uuid;

pub(super) type Listeners = Mutex<HashMap<(Uuid, String), Weak<Listener>>>;

pub(crate) struct Listener(tokio::task::JoinHandle<()>);

impl Drop for Listener {
    fn drop(&mut self) {
        self.0.abort();
    }
}

impl Updates {
    pub(crate) fn watch_deepseek(
        &self,
        history: &Arc<History>,
        generation: Uuid,
        id: &str,
    ) -> Option<Arc<Listener>> {
        let mut listeners = self.harness.lock().unwrap();
        let key = (generation, id.to_owned());
        if let Some(listener) = listeners.get(&key).and_then(Weak::upgrade) {
            return Some(listener);
        }
        listeners.retain(|_, listener| listener.strong_count() > 0);
        // Bound concurrent native waits independently of the number of specs
        // in a subscription. Reconciliation also covers the remaining keys.
        if listeners.len() >= 32 || !history.active(generation) {
            return None;
        }
        let history = history.clone();
        let changes = self.live_invalidations.clone();
        let id = id.to_owned();
        let task = tokio::spawn(async move {
            let signal = Invalidation::Deepseek {
                generation,
                id: id.clone(),
            };
            while history.active(generation) {
                if let Some(mut watch) = history.watch_session(generation, id.clone()).await {
                    // Reconcile changes between the last web read and acquiring
                    // the first cursor, including after a plugin reload.
                    if history.active(generation) {
                        let _ = changes.send(signal.clone());
                    }
                    while history.active(generation) {
                        match watch.changed().await {
                            Ok(true) if history.active(generation) => {
                                let _ = changes.send(signal.clone());
                                sleep(Duration::from_millis(75)).await;
                            }
                            Ok(false) => continue,
                            _ => break,
                        }
                    }
                }
                sleep(Duration::from_secs(3)).await;
            }
        });
        let listener = Arc::new(Listener(task));
        listeners.insert(key, Arc::downgrade(&listener));
        Some(listener)
    }
}

pub(super) async fn reconcile(history: &Arc<History>, keys: &HashSet<Key>, values: &mut Versions) {
    let active = history.current().map(|entry| entry.generation);
    let mut selected = HashSet::new();
    let mut watched = Vec::new();
    for key in keys {
        let generation = match key {
            Key::DeepseekList(generation) | Key::DeepseekSession { generation, .. } => *generation,
            _ => continue,
        };
        if Some(generation) != active {
            values.insert(key.clone(), None);
            continue;
        }
        if let Key::DeepseekSession { id, .. } = key {
            selected.insert(id.clone());
        }
        watched.push(key);
    }
    let Some(generation) = active.filter(|_| !watched.is_empty()) else {
        return;
    };
    let revisions = history.revisions(generation, selected).await;
    for key in watched {
        let stamp = revisions.as_ref().and_then(|(list, sessions)| match key {
            Key::DeepseekSession { id, .. } => sessions.get(id).copied(),
            _ => Some(*list),
        });
        values.insert(key.clone(), stamp);
    }
}
