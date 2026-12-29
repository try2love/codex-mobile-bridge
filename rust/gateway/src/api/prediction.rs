//! Manual samples share the original options and five-minute in-memory lifetime.
//! Each provider supplies a digest bound to its own verified source and login.
use serde::Deserialize;
use std::{
    collections::{HashSet, VecDeque},
    sync::Mutex,
    time::{Duration, Instant},
};

type Key = [u8; 32];

#[derive(Deserialize, serde::Serialize)]
#[serde(tag = "mode", rename_all = "lowercase", deny_unknown_fields)]
pub(super) enum Options {
    Native {
        account: String,
    },
    Custom {
        account: String,
        #[serde(default)]
        model: String,
        #[serde(default)]
        effort: String,
        #[serde(default)]
        prompt: String,
    },
}

struct Cached {
    scope: Key,
    options: Key,
    text: String,
    created: Instant,
}

#[derive(Default)]
pub(super) struct Samples {
    busy: Mutex<HashSet<Key>>,
    cache: Mutex<VecDeque<Cached>>,
}

pub(super) struct Reservation<'a>(&'a Samples, Key);

impl Drop for Reservation<'_> {
    fn drop(&mut self) {
        self.0.busy.lock().unwrap().remove(&self.1);
    }
}

impl Samples {
    pub(super) fn claim(&self, scope: Key) -> Option<Reservation<'_>> {
        self.busy
            .lock()
            .unwrap()
            .insert(scope)
            .then(|| Reservation(self, scope))
    }

    pub(super) fn lookup(&self, scope: Key, options: Key) -> Option<String> {
        let mut cache = self.cache.lock().unwrap();
        cache.retain(|entry| entry.created.elapsed() < Duration::from_secs(300));
        cache
            .iter()
            .find(|entry| entry.scope == scope && entry.options == options)
            .map(|entry| entry.text.clone())
    }

    pub(super) fn remember(&self, scope: Key, options: Key, text: &str) {
        let mut cache = self.cache.lock().unwrap();
        cache.push_front(Cached {
            scope,
            options,
            text: text.to_owned(),
            created: Instant::now(),
        });
        cache.truncate(32);
    }
}
