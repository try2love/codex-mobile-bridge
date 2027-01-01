use crate::codec::{JsonSaver, JsonValue, default_private_json_saver, read_json_object_or_empty};
use anyhow::{Result, bail, ensure};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
use uuid::Uuid;

pub const MAX_SESSION_ID_LENGTH: usize = 512;
pub const MAX_PIN_REVISION: u64 = 9_007_199_254_740_991;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PinSyncVersion {
    pub client_id: Uuid,
    pub revision: u64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PinResult {
    pub id: String,
    pub bridge_pinned: bool,
    pub client_id: Option<String>,
    pub revision: Option<u64>,
}

/// All listeners and providers updating the same file share its write lock.
struct PinFile {
    path: PathBuf,
    lock: Mutex<()>,
    save: JsonSaver,
}

/// Bridge display preferences, independent of the native client's pins.
#[derive(Clone)]
pub struct SessionPins {
    file: Arc<PinFile>,
    environment: String,
}

impl SessionPins {
    pub fn new(directory: impl AsRef<Path>, environment: impl Into<String>) -> Self {
        Self::with_saver(directory, environment, default_private_json_saver())
    }

    pub fn with_saver(
        directory: impl AsRef<Path>,
        environment: impl Into<String>,
        save: JsonSaver,
    ) -> Self {
        Self {
            file: Arc::new(PinFile {
                path: directory.as_ref().join("session-pins.json"),
                lock: Mutex::new(()),
                save,
            }),
            environment: environment.into(),
        }
    }

    pub fn scoped(&self, environment: String) -> Self {
        Self {
            file: self.file.clone(),
            environment,
        }
    }

    pub fn path(&self) -> &Path {
        &self.file.path
    }

    fn read_root(&self) -> Result<BTreeMap<String, JsonValue>> {
        read_json_object_or_empty(self.path(), "聊天置顶记录无效")
    }

    pub fn identifiers(&self) -> Result<Vec<String>> {
        let _guard = self.file.lock.lock().unwrap();
        let root = self.read_root()?;
        let Some(entry) = root.get(&self.environment) else {
            return Ok(Vec::new());
        };
        let Some(items) = entry.as_array() else {
            bail!("聊天置顶记录无效");
        };
        let mut out = Vec::with_capacity(items.len());
        for item in items {
            let Some(id) = item.as_str() else {
                bail!("聊天置顶记录无效");
            };
            out.push(id.to_owned());
        }
        Ok(out)
    }

    pub fn set(
        &self,
        identifier: &str,
        pinned: bool,
        client_id: Option<&str>,
        revision: Option<i64>,
    ) -> Result<PinResult> {
        ensure!(
            !identifier.is_empty() && identifier.len() <= MAX_SESSION_ID_LENGTH,
            "会话标识无效"
        );
        ensure!(
            client_id.is_some() == revision.is_some(),
            "聊天置顶同步标识无效"
        );
        let parsed_sync = if let (Some(raw_client), Some(raw_rev)) = (client_id, revision) {
            let canonical_client = Uuid::parse_str(raw_client)
                .map_err(|_| anyhow::anyhow!("聊天置顶同步标识无效"))?
                .to_string();
            ensure!(
                raw_rev > 0 && (raw_rev as u64) <= MAX_PIN_REVISION,
                "聊天置顶同步版本无效"
            );
            Some((canonical_client, raw_rev as u64))
        } else {
            None
        };

        let _guard = self.file.lock.lock().unwrap();
        let mut root = self.read_root()?;
        let mut identifiers = BTreeSet::new();
        if let Some(existing) = root.get(&self.environment) {
            let Some(items) = existing.as_array() else {
                bail!("聊天置顶记录无效");
            };
            for item in items {
                let Some(text) = item.as_str() else {
                    bail!("聊天置顶记录无效");
                };
                identifiers.insert(text.to_owned());
            }
        }

        if let Some((ref canonical_client, rev)) = parsed_sync {
            let client_revisions = root
                .entry("_clientRevisions".into())
                .or_insert_with(|| JsonValue::Object(BTreeMap::new()))
                .as_object_mut()
                .ok_or_else(|| anyhow::anyhow!("聊天置顶记录无效"))?;
            let env_revisions = client_revisions
                .entry(self.environment.clone())
                .or_insert_with(|| JsonValue::Object(BTreeMap::new()))
                .as_object_mut()
                .ok_or_else(|| anyhow::anyhow!("聊天置顶记录无效"))?;
            let id_revisions = env_revisions
                .entry(identifier.to_owned())
                .or_insert_with(|| JsonValue::Object(BTreeMap::new()))
                .as_object_mut()
                .ok_or_else(|| anyhow::anyhow!("聊天置顶记录无效"))?;
            let previous = match id_revisions.get(canonical_client) {
                Some(JsonValue::Int(v)) if *v >= 0 => *v as u64,
                None => 0,
                _ => bail!("聊天置顶记录无效"),
            };
            if rev <= previous {
                return Ok(PinResult {
                    id: identifier.to_owned(),
                    bridge_pinned: identifiers.contains(identifier),
                    client_id: Some(canonical_client.clone()),
                    revision: Some(previous),
                });
            }
            id_revisions.insert(canonical_client.clone(), JsonValue::Int(rev as i64));
        }

        if pinned {
            identifiers.insert(identifier.to_owned());
        } else {
            identifiers.remove(identifier);
        }

        root.insert(
            self.environment.clone(),
            JsonValue::Array(identifiers.into_iter().map(JsonValue::Str).collect()),
        );
        (self.file.save)(self.path(), &JsonValue::Object(root))?;

        Ok(PinResult {
            id: identifier.to_owned(),
            bridge_pinned: pinned,
            client_id: parsed_sync.as_ref().map(|(c, _)| c.clone()),
            revision: parsed_sync.map(|(_, r)| r),
        })
    }
}

/// Sort Bridge-pinned rows ahead of unpinned rows while preserving updatedAt descending order
/// within each group (independent of native `is_pinned` flags).
pub fn paginate_with_bridge_pins<T: Clone>(
    rows: &[T],
    pinned_ids: &[String],
    offset: usize,
    limit: usize,
    id_of: impl Fn(&T) -> &str,
    updated_at_of: impl Fn(&T) -> i64,
) -> Vec<T> {
    let pin_set: BTreeSet<&str> = pinned_ids.iter().map(String::as_str).collect();
    let mut ordered: Vec<(usize, &T)> = rows.iter().enumerate().collect();
    ordered.sort_by(|(idx_a, a), (idx_b, b)| {
        let a_pinned = pin_set.contains(id_of(a));
        let b_pinned = pin_set.contains(id_of(b));
        b_pinned
            .cmp(&a_pinned)
            .then_with(|| updated_at_of(b).cmp(&updated_at_of(a)))
            .then_with(|| idx_a.cmp(idx_b))
    });
    ordered
        .into_iter()
        .skip(offset)
        .take(limit)
        .map(|(_, row)| row.clone())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn temp_home() -> PathBuf {
        let path = std::env::temp_dir().join(format!("cmb-pins-{}", Uuid::new_v4()));
        fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn bridge_pins_shared_between_clients_and_isolated_by_environment() -> Result<()> {
        let home = temp_home();
        let sid = Uuid::new_v4().to_string();
        let web = SessionPins::new(&home, "local:/fixture/.codex");
        let app = SessionPins::new(&home, "local:/fixture/.codex");
        let wsl = SessionPins::new(&home, "wsl:fixture:user:/home/user/.codex");

        web.set(&sid, true, None, None)?;
        assert_eq!(app.identifiers()?, vec![sid.clone()]);
        assert!(wsl.identifiers()?.is_empty());

        app.set(&sid, false, None, None)?;
        assert!(web.identifiers()?.is_empty());

        assert!(web.set("", true, None, None).is_err());
        assert!(web.set(&"x".repeat(513), true, None, None).is_err());
        let _ = fs::remove_dir_all(&home);
        Ok(())
    }

    #[test]
    fn pin_revisions_reject_late_writes_after_reload_with_opaque_ids() -> Result<()> {
        let home = temp_home();
        let client = Uuid::new_v4().to_string();
        let pins = SessionPins::new(&home, "claude");
        let sid = "ssh:fixture:opaque/session-id";

        pins.set(sid, true, None, None)?;
        pins.set(sid, false, Some(&client), Some(2))?;

        let reloaded = SessionPins::new(&home, "claude");
        let before = fs::read(reloaded.path())?;
        let stale = reloaded.set(sid, true, Some(&client), Some(1))?;
        assert!(!stale.bridge_pinned);
        assert_eq!(stale.revision, Some(2));
        assert_eq!(fs::read(reloaded.path())?, before);
        assert!(reloaded.identifiers()?.is_empty());

        let second_client = Uuid::new_v4().to_string();
        reloaded.set(sid, true, Some(&second_client), Some(1))?;
        assert_eq!(reloaded.identifiers()?, vec![sid.to_owned()]);

        for invalid_revision in [0_i64, -1, 9_007_199_254_740_992] {
            assert!(
                pins.set(sid, true, Some(&client), Some(invalid_revision))
                    .is_err()
            );
        }
        assert!(pins.set(sid, true, Some(&client), None).is_err());
        assert!(pins.set(sid, true, None, Some(1)).is_err());
        assert!(pins.set(sid, true, Some("not-a-uuid"), Some(3)).is_err());

        let _ = fs::remove_dir_all(&home);
        Ok(())
    }

    #[test]
    fn old_pin_is_sorted_before_pagination_but_default_order_stays_recent() {
        #[derive(Clone, Debug)]
        struct Row {
            id: String,
            updated_at: i64,
            _native_pinned: bool,
        }
        let rows: Vec<Row> = (0..150)
            .map(|i| Row {
                id: i.to_string(),
                updated_at: i,
                _native_pinned: i == 149,
            })
            .collect();

        let default_page = paginate_with_bridge_pins(&rows, &[], 0, 2, |r| &r.id, |r| r.updated_at);
        assert_eq!(
            default_page.iter().map(|r| &r.id).collect::<Vec<_>>(),
            vec!["149", "148"]
        );

        let pinned_page =
            paginate_with_bridge_pins(&rows, &["0".to_owned()], 0, 2, |r| &r.id, |r| r.updated_at);
        assert_eq!(
            pinned_page.iter().map(|r| &r.id).collect::<Vec<_>>(),
            vec!["0", "149"]
        );

        let offset_page =
            paginate_with_bridge_pins(&rows, &["0".to_owned()], 1, 2, |r| &r.id, |r| r.updated_at);
        assert_eq!(
            offset_page.iter().map(|r| &r.id).collect::<Vec<_>>(),
            vec!["149", "148"]
        );
    }
}
