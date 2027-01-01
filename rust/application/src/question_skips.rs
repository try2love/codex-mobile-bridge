use crate::codec::{
    JsonSaver, JsonValue, default_private_json_saver, read_json_object_or_empty, sha256_hex,
};
use anyhow::{Result, bail};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::Mutex,
};

pub const ASYNC_QUESTION_METHOD: &str = "bridge/requestUserInputAsync";

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PendingQuestionItem {
    pub id: String,
    pub question: String,
    pub options: Vec<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PendingInteractionRequest {
    pub id: String,
    pub method: String,
    pub questions: Vec<PendingQuestionItem>,
    pub extra: BTreeMap<String, String>,
}

/// Deterministic JSON tuple key `["<thread_id>","<request_id>"]` (`question_skips.py::QuestionSkips._key`).
pub fn question_skip_key(thread_id: &str, request_id: &str) -> String {
    JsonValue::Array(vec![
        JsonValue::Str(thread_id.to_owned()),
        JsonValue::Str(request_id.to_owned()),
    ])
    .to_compact_string()
}

pub fn question_skips_file_name(scope: &str) -> String {
    format!("question-skips-{}.json", sha256_hex(scope.as_bytes()))
}

/// Gateway-owned async-question dismissals, separate from native answers/approvals (`question_skips.py::QuestionSkips`).
pub struct QuestionSkips {
    path: PathBuf,
    save: JsonSaver,
    records: Mutex<BTreeMap<String, Vec<String>>>,
}

impl QuestionSkips {
    pub fn new(directory: impl AsRef<Path>, scope: &str) -> Result<Self> {
        Self::with_saver(directory, scope, default_private_json_saver())
    }

    pub fn with_saver(directory: impl AsRef<Path>, scope: &str, save: JsonSaver) -> Result<Self> {
        let path = directory.as_ref().join(question_skips_file_name(scope));
        let raw = read_json_object_or_empty(&path, "跳过问题记录无效")?;
        let mut records = BTreeMap::new();
        for (key, value) in raw {
            let Some(arr) = value.as_array() else {
                bail!("跳过问题记录无效");
            };
            let mut ids = Vec::with_capacity(arr.len());
            for item in arr {
                let Some(text) = item.as_str() else {
                    bail!("跳过问题记录无效");
                };
                ids.push(text.to_owned());
            }
            records.insert(key, ids);
        }
        Ok(Self {
            path,
            save,
            records: Mutex::new(records),
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn contains(&self, thread_id: &str, request_id: &str, question_id: &str) -> bool {
        let records = self.records.lock().unwrap();
        let key = question_skip_key(thread_id, request_id);
        records
            .get(&key)
            .is_some_and(|questions| questions.iter().any(|q| q == question_id))
    }

    pub fn skip(&self, thread_id: &str, request_id: &str, question_id: &str) -> Result<()> {
        let mut records = self.records.lock().unwrap();
        let key = question_skip_key(thread_id, request_id);
        if records
            .get(&key)
            .is_some_and(|previous| previous.iter().any(|q| q == question_id))
        {
            return Ok(());
        }
        let mut updated = records.clone();
        updated.entry(key).or_default().push(question_id.to_owned());

        let encoded = JsonValue::Object(
            updated
                .iter()
                .map(|(k, vals)| {
                    (
                        k.clone(),
                        JsonValue::Array(vals.iter().cloned().map(JsonValue::Str).collect()),
                    )
                })
                .collect(),
        );
        (self.save)(&self.path, &encoded)?;
        *records = updated;
        Ok(())
    }

    pub fn project(
        &self,
        thread_id: &str,
        requests: &[PendingInteractionRequest],
    ) -> Vec<PendingInteractionRequest> {
        let records = self.records.lock().unwrap();
        let mut result = Vec::with_capacity(requests.len());
        for request in requests {
            if request.method != ASYNC_QUESTION_METHOD {
                result.push(request.clone());
                continue;
            }
            let key = question_skip_key(thread_id, &request.id);
            let skipped = records.get(&key);
            let remaining: Vec<PendingQuestionItem> = request
                .questions
                .iter()
                .filter(|q| !skipped.is_some_and(|list| list.iter().any(|s| s == &q.id)))
                .cloned()
                .collect();
            if !remaining.is_empty() {
                let mut filtered = request.clone();
                filtered.questions = remaining;
                result.push(filtered);
            }
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use uuid::Uuid;

    fn temp_dir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("cmb-qskips-{}", Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn question(id: &str) -> PendingQuestionItem {
        PendingQuestionItem {
            id: id.to_owned(),
            question: format!("Question {id}"),
            options: vec![],
        }
    }

    #[test]
    fn isolation_by_configuration_host_thread_turn_and_question() -> Result<()> {
        let dir = temp_dir();
        let first = QuestionSkips::new(&dir, "local:/one/.codex")?;
        first.skip("thread", "async:turn:card", "question")?;

        for scope in ["local:/two/.codex", "ssh:/one/.codex"] {
            assert!(!QuestionSkips::new(&dir, scope)?.contains(
                "thread",
                "async:turn:card",
                "question"
            ));
        }
        assert!(!first.contains("other-thread", "async:turn:card", "question"));
        assert!(!first.contains("thread", "async:other-turn:card", "question"));
        assert!(!first.contains("thread", "async:turn:card", "other-question"));

        let restored = QuestionSkips::new(&dir, "local:/one/.codex")?;
        assert!(restored.contains("thread", "async:turn:card", "question"));

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(restored.path())?.permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }

        let _ = fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn failed_save_does_not_hide_question_or_leave_false_receipt() -> Result<()> {
        let dir = temp_dir();
        let store =
            QuestionSkips::with_saver(&dir, "fixture", Box::new(|_, _| bail!("full disk")))?;
        let request = PendingInteractionRequest {
            id: "card".into(),
            method: ASYNC_QUESTION_METHOD.into(),
            questions: vec![question("one"), question("two")],
            extra: BTreeMap::new(),
        };
        assert!(store.skip("thread", "card", "one").is_err());
        assert_eq!(
            store.project("thread", std::slice::from_ref(&request)),
            vec![request]
        );
        assert!(!store.contains("thread", "card", "one"));
        let _ = fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn projection_preserves_approvals_and_never_mutates_native_history() -> Result<()> {
        let dir = temp_dir();
        let store = QuestionSkips::new(&dir, "fixture")?;
        store.skip("thread", "card", "one")?;

        let async_request = PendingInteractionRequest {
            id: "card".into(),
            method: ASYNC_QUESTION_METHOD.into(),
            questions: vec![question("one"), question("two")],
            extra: BTreeMap::new(),
        };
        let approval = PendingInteractionRequest {
            id: "card".into(),
            method: "item/tool/requestUserInput".into(),
            questions: vec![question("one"), question("two")],
            extra: BTreeMap::new(),
        };
        let before = vec![async_request.clone(), approval.clone()];
        let projected = store.project("thread", &before);

        assert_eq!(
            projected,
            vec![
                PendingInteractionRequest {
                    questions: vec![question("two")],
                    ..async_request
                },
                approval,
            ]
        );
        assert_eq!(before[0].questions.len(), 2);

        // Skipping all questions omits the empty async card
        store.skip("thread", "card", "two")?;
        assert_eq!(store.project("thread", &before).len(), 1);

        let _ = fs::remove_dir_all(&dir);
        Ok(())
    }
}
