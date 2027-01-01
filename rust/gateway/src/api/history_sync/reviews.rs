//! The public summary selects recorded activities. It never names a readable path.
use super::{Gateway, changed, digest, invalid, projection::Row, source::Source};
use axum::response::Response;
use bridge_domain::{
    HistoryFileRequest, HistoryFileSource,
    recorded_edit::{EditEvidence, RecordedContext, RecordedEdit},
};
use serde_json::{Value, json};
use std::collections::HashMap;

struct File<'a> {
    path: String,
    added: u64,
    removed: u64,
    sources: Option<Vec<HistoryFileSource>>,
    edits: Vec<&'a RecordedEdit>,
}

impl File<'_> {
    fn context(&self) -> Option<&RecordedContext> {
        // Separate edits to one path cannot prove a single file version.
        let [edit] = self.edits.as_slice() else {
            return None;
        };
        edit.context.as_ref()
    }
}

pub(super) struct Review<'a> {
    pub turn: String,
    pub data: Value,
    files: Vec<File<'a>>,
}

impl Review<'_> {
    pub fn context(&self, index: usize, offset: usize) -> Result<Value, Response> {
        let file = self.files.get(index).ok_or_else(invalid)?;
        let context = file.context().ok_or_else(changed)?;
        if offset >= context.omitted.len() {
            return Err(invalid());
        }
        let mut text = String::new();
        let mut chars = 0;
        let mut end = offset;
        for line in context.omitted.iter().skip(offset).take(20 - offset % 20) {
            chars += line.chars().count() + 1;
            if chars > HistoryFileRequest::CHARS {
                break;
            }
            text.push_str(line);
            text.push('\n');
            end += 1;
        }
        if end == offset {
            return Err(invalid());
        }
        let next = (end < context.omitted.len()).then_some(end);
        Ok(
            json!({"key":self.data["key"],"version":self.version(),"fileIndex":index,"fileContext":1,
            "available":true,"offset":offset,"next":next,"text":text,"files":[]}),
        )
    }

    pub fn version(&self) -> &str {
        self.data["version"].as_str().unwrap()
    }

    pub async fn body(
        &self,
        service: &Gateway,
        source: &Source,
        index: usize,
        offset: usize,
        condition: Option<&str>,
    ) -> Result<Value, Response> {
        let file = self.files.get(index).ok_or_else(invalid)?;
        let mut value = json!({
            "key":self.data["key"], "version":self.version(), "fileIndex":index,
            "available":false, "offset":offset, "next":null, "text":"", "files":[],
        });
        if !file.edits.is_empty() {
            if file.edits.len() > HistoryFileRequest::MAX_SOURCES {
                return Ok(value);
            }
            let mut chars = file.edits.iter().flat_map(|edit| edit.patch.chars());
            if offset > 0 && chars.nth(offset - 1).is_none() {
                return Err(invalid());
            }
            let text: String = chars.by_ref().take(HistoryFileRequest::CHARS).collect();
            if text.is_empty() {
                return Err(invalid());
            }
            value["available"] = json!(true);
            if chars.next().is_some() {
                value["next"] = json!(offset + HistoryFileRequest::CHARS);
            }
            if offset == 0
                && let Some(context) = file.context()
            {
                value["context"] = json!({"gaps":context.gaps,"complete":true});
            }
            if condition == Some(self.version()) {
                value["notModified"] = json!(true);
                value["reusedBytes"] = json!(text.len());
                value.as_object_mut().unwrap().remove("text");
            } else {
                value["text"] = Value::String(text);
            }
            return Ok(value);
        }
        let Some(sources) = &file.sources else {
            return Ok(value);
        };
        let request = HistoryFileRequest {
            selection: uuid::Uuid::new_v4(),
            sources: sources.clone(),
            offset,
        };
        let selection = request.selection;
        let patch = source.file_patch(service, request).await?;
        let count = patch.text.chars().count();
        if patch.selection != selection
            || patch.path != file.path
            || patch.offset != offset
            || count > HistoryFileRequest::CHARS
            || patch
                .next
                .is_some_and(|next| next <= offset || next != offset + count)
            || !patch.available
                && (!patch.text.is_empty() || patch.next.is_some() || patch.complete_file)
        {
            return Err(changed());
        }
        value["available"] = json!(patch.available);
        value["next"] = json!(patch.next);
        if patch.complete_file {
            value["context"] = json!({"gaps":[0,0],"complete":true});
        }
        if condition == Some(self.version()) {
            value["notModified"] = json!(true);
            value["reusedBytes"] = json!(patch.text.len());
            value.as_object_mut().unwrap().remove("text");
        } else {
            value["text"] = json!(patch.text);
        }
        Ok(value)
    }
}

struct Builder<'a> {
    scope: String,
    files: Vec<File<'a>>,
    proofs: Vec<(String, String)>,
    too_large: bool,
}

impl<'a> Builder<'a> {
    fn new(row: &Row) -> Self {
        Self {
            scope: row.scope.clone(),
            files: vec![],
            proofs: vec![],
            too_large: false,
        }
    }
    fn file(&mut self, path: &str, added: u64, removed: u64) -> Option<&mut File<'a>> {
        let index = match self.files.iter().position(|file| file.path == path) {
            Some(i) => i,
            None if self.files.len() < 128 => {
                self.files.push(File {
                    path: path.to_owned(),
                    added: 0,
                    removed: 0,
                    sources: Some(vec![]),
                    edits: vec![],
                });
                self.files.len() - 1
            }
            None => {
                self.too_large = true;
                return None;
            }
        };
        let file = &mut self.files[index];
        file.added = file.added.saturating_add(added);
        file.removed = file.removed.saturating_add(removed);
        Some(file)
    }
}

pub(super) fn summary_key(scope: &str, turn: &str) -> String {
    format!("{}-0", digest((scope, turn, "recorded-files")))
}

#[derive(Default)]
pub(super) struct Reviews<'a> {
    entries: HashMap<String, Review<'a>>,
    turns: HashMap<String, String>,
}

impl<'a> Reviews<'a> {
    pub fn new(rows: &'a [Row], desktop: bool) -> Self {
        let mut builders = HashMap::new();
        let mut ends = HashMap::<String, u64>::new();
        let mut interrupted = std::collections::HashSet::new();
        let mut completed = std::collections::HashSet::new();
        let mut calls = HashMap::new();
        let mut receipts = HashMap::new();
        // Match only unique calls inside a single turn, after joining native pages.
        for (position, row) in rows.iter().enumerate() {
            let Some(turn) = row.data["turnId"].as_str() else {
                continue;
            };
            match &row.edit {
                Some(EditEvidence::Call { id, path }) => {
                    calls
                        .entry((turn, id))
                        .and_modify(|v| *v = None)
                        .or_insert(Some((position, path)));
                }
                Some(EditEvidence::Result { id, .. }) => {
                    *receipts.entry((turn, id)).or_insert(0usize) += 1
                }
                _ => (),
            }
        }
        for (position, row) in rows.iter().enumerate() {
            let Some(turn) = row.data["turnId"].as_str() else {
                continue;
            };
            ends.insert(
                turn.to_owned(),
                row.data["order"].as_u64().unwrap_or(position as u64),
            );
            if matches!(
                row.data["turnStatus"].as_str(),
                Some("interrupted" | "failed")
            ) {
                interrupted.insert(turn.to_owned());
            }
            if row.data["turnStatus"] == "completed"
                && (!desktop
                    || row.data["role"] == "assistant" && row.data["phase"] == "final_answer")
            {
                completed.insert(turn.to_owned());
            }
            if let Some(evidence) = &row.edit {
                let edits = match evidence {
                    EditEvidence::Call { .. } => continue,
                    EditEvidence::Result { id, edits } => {
                        let Some(Some((start, path))) = calls.get(&(turn, id)) else {
                            continue;
                        };
                        if *start >= position
                            || receipts.get(&(turn, id)) != Some(&1)
                            || path
                                .as_ref()
                                .is_some_and(|expected| edits.iter().any(|e| &e.path != expected))
                        {
                            continue;
                        }
                        edits
                    }
                    EditEvidence::Applied(edits) => edits,
                };
                let builder = builders
                    .entry(turn.to_owned())
                    .or_insert_with(|| Builder::new(row));
                builder.proofs.push((row.key().to_owned(), digest(edits)));
                for edit in edits {
                    if let Some(file) =
                        builder.file(&edit.path, edit.added as u64, edit.removed as u64)
                    {
                        file.edits.push(edit);
                    }
                }
                continue;
            }
            if row.data["kind"] != "fileChange" {
                continue;
            }
            let Some(native) = &row.native else { continue };
            let Some(files) = row.data["activityFiles"].as_array() else {
                continue;
            };
            let builder = builders
                .entry(turn.to_owned())
                .or_insert_with(|| Builder::new(row));
            builder
                .proofs
                .push((row.key().to_owned(), native.version.clone()));
            for (index, stats) in files.iter().enumerate() {
                let Some(path) = stats["path"].as_str() else {
                    continue;
                };
                let Some(file) = builder.file(
                    path,
                    stats["added"].as_u64().unwrap_or(0),
                    stats["removed"].as_u64().unwrap_or(0),
                ) else {
                    continue;
                };
                if let Some(sources) = &mut file.sources {
                    if sources.len() < HistoryFileRequest::MAX_SOURCES {
                        sources.push(HistoryFileSource {
                            cursor: native.cursor.clone(),
                            version: native.version.clone(),
                            file_index: index,
                        });
                    } else {
                        file.sources = None;
                    }
                }
            }
        }
        let mut result = Self::default();
        for (turn, builder) in builders {
            if builder.too_large
                || interrupted.contains(&turn)
                || !completed.contains(&turn)
                || builder.files.is_empty()
            {
                continue;
            }
            let key = summary_key(&builder.scope, &turn);
            let files = builder
                .files
                .iter()
                .map(|file| json!({"path":file.path,"added":file.added,"removed":file.removed}))
                .collect::<Vec<_>>();
            let summary = json!({"count":files.len(),"added":builder.files.iter().fold(0u64,|sum,f|sum.saturating_add(f.added)),
                "removed":builder.files.iter().fold(0u64,|sum,f|sum.saturating_add(f.removed)),
                "basis":"recorded","files":files});
            let data = json!({"id":key,"key":key,"detailCursor":key,"role":"fileChanges","kind":"fileChanges",
                "activityType":"file-diff","turnId":turn,"order":ends[&turn].saturating_add(1),
                "text":"","version":digest((&summary,&builder.proofs)),"fileSummary":summary});
            if serde_json::to_vec(&data).unwrap().len() > 192 * 1024 {
                continue;
            }
            result.turns.insert(turn.clone(), key.clone());
            result.entries.insert(
                key,
                Review {
                    turn,
                    data,
                    files: builder.files,
                },
            );
        }
        result
    }

    pub fn get(&self, key: &str) -> Option<&Review<'a>> {
        self.entries.get(key)
    }

    pub fn append(&self, conversation: Vec<Value>) -> Vec<Value> {
        let mut result = Vec::with_capacity(conversation.len() + self.entries.len());
        let mut rows = conversation.into_iter().peekable();
        while let Some(row) = rows.next() {
            let turn = row["turnId"].as_str().unwrap_or_default().to_owned();
            result.push(row);
            if rows.peek().is_none_or(|next| next["turnId"] != turn)
                && let Some(key) = self.turns.get(&turn)
            {
                result.push(self.entries[key].data.clone());
            }
        }
        result
    }
}
