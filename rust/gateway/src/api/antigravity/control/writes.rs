//! Serialize ordinary writes across logins without making a native stop wait
//! for an RPC. The entry lives only while a request owns its guard.
use std::{collections::HashMap, sync::Mutex};
use uuid::Uuid;

#[derive(Default)]
pub(super) struct Writes(Mutex<HashMap<String, Activity>>);

#[derive(Default)]
struct Activity {
    pending: Option<Pending>,
    stopping: bool,
}

struct Pending {
    send: Option<(Uuid, String)>,
    cancelled: bool,
    dispatched: bool,
}

pub(super) struct Guard<'a> {
    writes: &'a Writes,
    session: &'a str,
    stop: bool,
}

impl Writes {
    pub(super) fn stopping(&self, session: &str) -> bool {
        self.0
            .lock()
            .unwrap()
            .get(session)
            .is_some_and(|entry| entry.stopping)
    }

    pub(super) fn begin<'a>(
        &'a self,
        session: &'a str,
        send: Option<(Uuid, String)>,
    ) -> Option<Guard<'a>> {
        let mut entries = self.0.lock().unwrap();
        let entry = entries.entry(session.to_owned()).or_default();
        if entry.pending.is_some() || entry.stopping {
            return None;
        }
        entry.pending = Some(Pending {
            send,
            cancelled: false,
            dispatched: false,
        });
        Some(Guard {
            writes: self,
            session,
            stop: false,
        })
    }

    /// Only an exact, still preparing send can be stopped on an idle snapshot.
    /// Once dispatched, an idle snapshot cannot establish the native outcome.
    pub(super) fn stop<'a>(
        &'a self,
        session: &'a str,
        binding: Uuid,
        expected: &str,
        active: bool,
    ) -> Option<Guard<'a>> {
        let mut entries = self.0.lock().unwrap();
        if !active {
            let pending = entries.get(session)?.pending.as_ref()?;
            let (owner, turn) = pending.send.as_ref()?;
            if *owner != binding || turn != expected || pending.dispatched || pending.cancelled {
                return None;
            }
        }
        let entry = entries.entry(session.to_owned()).or_default();
        if entry.stopping {
            return None;
        }
        entry.stopping = true;
        if let Some(pending) = &mut entry.pending {
            pending.cancelled = true;
        }
        Some(Guard {
            writes: self,
            session,
            stop: true,
        })
    }
}

impl Guard<'_> {
    /// A stop can finish while the native side conversation is being created.
    /// Its cancellation still applies to the pending first message.
    pub(super) fn cancelled(&self) -> bool {
        let entries = self.writes.0.lock().unwrap();
        entries[self.session]
            .pending
            .as_ref()
            .is_some_and(|pending| pending.cancelled)
    }

    pub(super) fn dispatch(&self) -> bool {
        if self.stop {
            return true;
        }
        let mut entries = self.writes.0.lock().unwrap();
        let pending = entries
            .get_mut(self.session)
            .unwrap()
            .pending
            .as_mut()
            .unwrap();
        if pending.cancelled || pending.dispatched {
            return false;
        }
        pending.dispatched = true;
        true
    }
}

impl Drop for Guard<'_> {
    fn drop(&mut self) {
        let mut entries = self.writes.0.lock().unwrap();
        let entry = entries.get_mut(self.session).unwrap();
        if self.stop {
            entry.stopping = false;
        } else {
            entry.pending = None;
        }
        if !entry.stopping && entry.pending.is_none() {
            entries.remove(self.session);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stop_revokes_prepared_send_without_unlocking_an_inflight_rpc() {
        let writes = Writes::default();
        let owner = Uuid::new_v4();
        let send = writes
            .begin("session", Some((owner, "idle".into())))
            .unwrap();
        assert!(writes.begin("session", None).is_none());
        assert!(
            writes
                .stop("session", Uuid::new_v4(), "idle", false)
                .is_none()
        );
        assert!(writes.stop("session", owner, "other", false).is_none());
        let stop = writes.stop("session", owner, "idle", false).unwrap();
        assert!(writes.stop("session", owner, "idle", true).is_none());
        drop(stop);
        assert!(!send.dispatch());
        drop(send);
        let send = writes
            .begin("session", Some((owner, "idle".into())))
            .unwrap();
        assert!(send.dispatch());
        assert!(writes.stop("session", owner, "idle", false).is_none());
        let stop = writes.stop("session", owner, "running", true).unwrap();
        assert!(send.cancelled());
        assert!(writes.begin("other", None).is_some());
        drop(send);
        assert!(writes.begin("session", None).is_none());
        drop(stop);
        assert!(writes.0.lock().unwrap().is_empty());
    }
}
