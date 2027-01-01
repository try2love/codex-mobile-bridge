use crate::codec::{JsonSaver, JsonValue, default_private_json_saver, read_json_object_or_empty};
use anyhow::{Result, bail};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::Mutex,
};
use uuid::Uuid;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CompactionStatus {
    Unknown,
    Accepted,
}

impl CompactionStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Unknown => "unknown",
            Self::Accepted => "accepted",
        }
    }

    fn parse(raw: &str) -> Option<Self> {
        match raw {
            "unknown" => Some(Self::Unknown),
            "accepted" => Some(Self::Accepted),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CompactionReceipt {
    pub id: String,
    pub session_id: String,
    pub status: CompactionStatus,
    pub message: String,
}

/// Durable receipts for explicitly requested native context maintenance (`compaction.py::CompactCommands`).
pub struct CompactCommands {
    path: PathBuf,
    save: JsonSaver,
    lock: Mutex<()>,
}

impl CompactCommands {
    pub fn new(directory: impl AsRef<Path>) -> Self {
        Self::with_saver(directory, default_private_json_saver())
    }

    pub fn with_saver(directory: impl AsRef<Path>, save: JsonSaver) -> Self {
        Self {
            path: directory.as_ref().join("session-compactions.json"),
            save,
            lock: Mutex::new(()),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn perform<F>(
        &self,
        session_id: &str,
        request_id: &str,
        prepare: impl FnOnce() -> Result<F>,
    ) -> Result<CompactionReceipt>
    where
        F: FnOnce() -> Result<()>,
    {
        Uuid::parse_str(session_id).map_err(|_| anyhow::anyhow!("会话标识无效"))?;
        Uuid::parse_str(request_id).map_err(|_| anyhow::anyhow!("压缩请求标识无效"))?;

        let _guard = self.lock.lock().unwrap();
        let mut entries = read_json_object_or_empty(&self.path, "会话压缩记录无效")?;

        if let Some(prior_val) = entries.get(request_id) {
            let prior = decode_receipt(prior_val)?;
            if prior.session_id != session_id {
                bail!("相同请求标识不能用于不同会话");
            }
            return Ok(prior);
        }

        for row_val in entries.values() {
            let row = decode_receipt(row_val)?;
            if row.session_id == session_id && row.status == CompactionStatus::Unknown {
                bail!("此前压缩结果尚未确认，请先在原客户端核对；不会重复提交");
            }
        }

        // Fresh native idle/identity checks precede the durable write intent.
        let dispatch = prepare()?;
        let mut receipt = CompactionReceipt {
            id: request_id.to_owned(),
            session_id: session_id.to_owned(),
            status: CompactionStatus::Unknown,
            message: "压缩结果尚未确认，请检查原会话；不会自动重复提交".into(),
        };
        entries.insert(request_id.to_owned(), encode_receipt(&receipt));
        (self.save)(&self.path, &JsonValue::Object(entries.clone()))?;

        if dispatch().is_err() {
            return Ok(receipt);
        }

        receipt.status = CompactionStatus::Accepted;
        receipt.message = "已提交上下文压缩".into();
        entries.insert(request_id.to_owned(), encode_receipt(&receipt));
        (self.save)(&self.path, &JsonValue::Object(entries))?;
        Ok(receipt)
    }
}

fn encode_receipt(receipt: &CompactionReceipt) -> JsonValue {
    let mut map = BTreeMap::new();
    map.insert("id".into(), JsonValue::Str(receipt.id.clone()));
    map.insert(
        "sessionId".into(),
        JsonValue::Str(receipt.session_id.clone()),
    );
    map.insert(
        "status".into(),
        JsonValue::Str(receipt.status.as_str().to_owned()),
    );
    map.insert("message".into(), JsonValue::Str(receipt.message.clone()));
    JsonValue::Object(map)
}

fn decode_receipt(value: &JsonValue) -> Result<CompactionReceipt> {
    let Some(obj) = value.as_object() else {
        bail!("会话压缩记录无效");
    };
    let id = obj
        .get("id")
        .and_then(JsonValue::as_str)
        .ok_or_else(|| anyhow::anyhow!("会话压缩记录无效"))?;
    let session_id = obj
        .get("sessionId")
        .and_then(JsonValue::as_str)
        .ok_or_else(|| anyhow::anyhow!("会话压缩记录无效"))?;
    let status = obj
        .get("status")
        .and_then(JsonValue::as_str)
        .and_then(CompactionStatus::parse)
        .ok_or_else(|| anyhow::anyhow!("会话压缩记录无效"))?;
    let message = obj
        .get("message")
        .and_then(JsonValue::as_str)
        .unwrap_or_default();
    Ok(CompactionReceipt {
        id: id.to_owned(),
        session_id: session_id.to_owned(),
        status,
        message: message.to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        sync::atomic::{AtomicUsize, Ordering},
    };

    fn temp_dir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("cmb-compact-{}", Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn ack_is_durable_and_never_replays() -> Result<()> {
        let root = temp_dir();
        let ledger = CompactCommands::new(&root);
        let sid = Uuid::new_v4().to_string();
        let rid = Uuid::new_v4().to_string();
        let prepares = AtomicUsize::new(0);
        let dispatches = AtomicUsize::new(0);

        let first = ledger.perform(&sid, &rid, || {
            prepares.fetch_add(1, Ordering::SeqCst);
            Ok(|| {
                dispatches.fetch_add(1, Ordering::SeqCst);
                Ok(())
            })
        })?;
        assert_eq!(first.status, CompactionStatus::Accepted);

        let reopened = CompactCommands::new(&root);
        let second = reopened.perform(&sid, &rid, || -> Result<fn() -> Result<()>> {
            prepares.fetch_add(1, Ordering::SeqCst);
            bail!("must not prepare again")
        })?;
        assert_eq!(second, first);
        assert_eq!(prepares.load(Ordering::SeqCst), 1);
        assert_eq!(dispatches.load(Ordering::SeqCst), 1);

        assert!(
            reopened
                .perform(
                    &Uuid::new_v4().to_string(),
                    &rid,
                    || -> Result<fn() -> Result<()>> { bail!("unreachable") }
                )
                .is_err()
        );
        let _ = fs::remove_dir_all(&root);
        Ok(())
    }

    #[test]
    fn lost_ack_survives_restart_and_blocks_new_request_id() -> Result<()> {
        let root = temp_dir();
        let ledger = CompactCommands::new(&root);
        let sid = Uuid::new_v4().to_string();
        let rid = Uuid::new_v4().to_string();
        let ledger_path = ledger.path().to_path_buf();
        let rid_check = rid.clone();

        let first = ledger.perform(&sid, &rid, || {
            Ok(move || {
                let raw = fs::read_to_string(&ledger_path)?;
                let parsed = JsonValue::parse(&raw)?;
                assert_eq!(
                    parsed
                        .as_object()
                        .unwrap()
                        .get(&rid_check)
                        .unwrap()
                        .as_object()
                        .unwrap()
                        .get("status")
                        .unwrap()
                        .as_str(),
                    Some("unknown")
                );
                bail!("native may have accepted")
            })
        })?;
        assert_eq!(first.status, CompactionStatus::Unknown);

        let reopened = CompactCommands::new(&root);
        let prepared = AtomicUsize::new(0);
        let same_req = reopened.perform(&sid, &rid, || -> Result<fn() -> Result<()>> {
            prepared.fetch_add(1, Ordering::SeqCst);
            bail!("unexpected prepare")
        })?;
        assert_eq!(same_req, first);

        assert!(
            reopened
                .perform(
                    &sid,
                    &Uuid::new_v4().to_string(),
                    || -> Result<fn() -> Result<()>> {
                        prepared.fetch_add(1, Ordering::SeqCst);
                        Ok(|| Ok(()))
                    }
                )
                .is_err()
        );
        assert_eq!(prepared.load(Ordering::SeqCst), 0);

        let _ = fs::remove_dir_all(&root);
        Ok(())
    }

    #[test]
    fn busy_preflight_is_not_recorded_as_unknown() -> Result<()> {
        let root = temp_dir();
        let ledger = CompactCommands::new(&root);
        let sid = Uuid::new_v4().to_string();
        let rid = Uuid::new_v4().to_string();

        assert!(
            ledger
                .perform(&sid, &rid, || -> Result<fn() -> Result<()>> {
                    bail!("busy")
                })
                .is_err()
        );
        assert!(!ledger.path().exists());

        let _ = fs::remove_dir_all(&root);
        Ok(())
    }
}
