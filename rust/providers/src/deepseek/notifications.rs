//! Read pending requests from the top-level list. Only a new, explicit
//! completed turn in a continuous native history may generate a completion.
use super::{CHANGED, Detail, INVALID, MAX_SEQUENCE, Session, Verified};
use anyhow::{Context, Result, ensure};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    cmp::Reverse,
    collections::{HashMap, HashSet},
    time::Duration,
};
use tokio::time::{Instant, timeout_at};
use uuid::Uuid;

#[derive(Default)]
pub struct NotificationScanner {
    source: Option<(Uuid, Uuid)>,
    sessions: HashMap<String, Observed>,
    attempted: u64,
}

#[derive(Default)]
struct Observed {
    pending: HashSet<Uuid>,
    last_attempt: u64,
    history: Option<HistoryTail>,
}

struct HistoryTail {
    stamp: (Option<Value>, Value),
    anchor: Option<[u8; 32]>,
}

pub enum Notice {
    Request(Uuid),
    Completion(Uuid),
}

impl Verified {
    pub async fn notification_session(&self, id: &str, request: Option<Uuid>) -> Result<bool> {
        let reader = self.connect().await?;
        let row = reader.target(self.pinned.instance_id, id).await?;
        Ok(row.archived == Some(false)
            && request.is_none_or(|value| {
                row.notification_requests(self.generation())
                    .contains(&value)
            }))
    }
}

impl NotificationScanner {
    pub async fn poll(
        &mut self,
        plugin: &Verified,
        generation: Uuid,
    ) -> Result<Vec<(String, Notice)>> {
        let deadline = Instant::now() + Duration::from_secs(4);
        let reader = plugin.connect().await?;
        let rows = reader.sessions().await?;
        let source = (generation, plugin.generation());
        if self.source != Some(source) {
            self.sessions.clear();
            self.source = Some(source);
        }
        let mut notices = Vec::new();
        let mut hot = Vec::new();
        let mut cold = Vec::new();
        let mut previous = std::mem::take(&mut self.sessions);
        for row in rows.iter().filter(|row| row.archived == Some(false)) {
            let id = row.public_id(plugin.pinned.instance_id);
            let mut state = previous.remove(&id).unwrap_or_default();
            let pending = row.notification_requests(plugin.generation());
            for request in pending.difference(&state.pending) {
                notices.push((id.clone(), Notice::Request(*request)));
            }
            state.pending = pending;
            let stamp = (row.updated_at.clone(), row.status.clone());
            let changed = state
                .history
                .as_ref()
                .is_some_and(|tail| tail.stamp != stamp);
            if changed || row.status == "active" || state.history.is_none() {
                let queue = if changed || row.status == "active" {
                    &mut hot
                } else {
                    &mut cold
                };
                queue.push((state.last_attempt, id.clone(), row));
            }
            self.sessions.insert(id, state);
        }
        // Count failures towards the same eight-read budget and rotate both
        // queues, reserving a cold baseline even during sustained activity.
        hot.sort_by_key(|(attempt, _, _)| *attempt);
        cold.sort_by_key(|(attempt, _, row)| {
            (
                *attempt,
                Reverse(row.updated_at.as_ref().and_then(Value::as_u64)),
            )
        });
        // Serve one cold page immediately after the first active session. A
        // slow detail must not discard pending requests at the outer timeout.
        let mut active = hot.into_iter();
        let mut baseline = cold.into_iter();
        let first = [active.next(), baseline.next()];
        let order = first.into_iter().flatten().chain(active).chain(baseline);
        for (_, id, row) in order.take(8) {
            let now = Instant::now();
            if now >= deadline {
                break;
            }
            self.attempted += 1;
            let state = self.sessions.get_mut(&id).unwrap();
            state.last_attempt = self.attempted;
            let until = deadline.min(now + Duration::from_secs(1));
            let Ok(Ok(detail)) = timeout_at(until, reader.detail(&row.id, None, 32)).await else {
                continue;
            };
            if let Ok(completed) = state.advance(row, &detail) {
                for turn in completed {
                    let event = Uuid::new_v5(
                        &plugin.pinned.instance_id,
                        format!("{id}:{turn}").as_bytes(),
                    );
                    notices.push((id.clone(), Notice::Completion(event)));
                }
            }
        }
        plugin.recheck()?;
        Ok(notices)
    }
}

impl Observed {
    fn advance(&mut self, row: &Session, detail: &Detail) -> Result<Vec<u64>> {
        // The plugin supplies archive membership on list, not on detail.
        ensure!(
            row.archived == Some(false)
                && detail.connected
                && row.matches_runtime(&detail.session)
                && detail.session.archived != Some(true),
            CHANGED
        );
        ensure!(detail.records.len() <= 16384, INVALID);
        let mut completed = Vec::new();
        let previous = self.history.as_ref().and_then(|tail| tail.anchor);
        let mut continuous =
            self.history.is_some() && previous.is_none() && !detail.history.has_more;
        let mut last = None;
        let mut anchor = None;
        for record in &detail.records {
            let event = &record["event"];
            let seq = event["seq"].as_u64().context(INVALID)?;
            ensure!(seq <= MAX_SEQUENCE && last.is_none_or(|n| n < seq), INVALID);
            last = Some(seq);
            anchor = Some(Sha256::digest(serde_json::to_vec(event)?).into());
            if previous == anchor {
                continuous = true;
            } else if continuous
                && event["type"] == "turn/end"
                && event["data"]["reason"]["kind"] == "completed"
                && let Some(turn) = event["data"]["turn"]
                    .as_u64()
                    .filter(|n| *n <= MAX_SEQUENCE)
            {
                completed.push(turn);
            }
        }
        self.history = Some(HistoryTail {
            stamp: (row.updated_at.clone(), row.status.clone()),
            anchor,
        });
        Ok(completed)
    }
}
