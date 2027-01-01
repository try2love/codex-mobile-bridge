use super::{checked_record, payload_version, project_activity};
use anyhow::{Context, Result, ensure};
use bridge_domain::{HistoryFilePatch, HistoryFileRequest, Session};
use serde_json::Value;
use std::path::{Path, PathBuf};

// A native add/delete stores file contents in diff, not patch syntax.
fn whole_file(content: &str, add: bool) -> String {
    let count = content.lines().count();
    let start = usize::from(count > 0);
    let mut patch = if add {
        format!("@@ -0,0 +{start},{count} @@\n")
    } else {
        format!("@@ -{start},{count} +0,0 @@\n")
    };
    for line in content.lines() {
        patch.push(if add { '+' } else { '-' });
        patch.push_str(line);
        patch.push('\n');
    }
    if !content.is_empty() && !content.ends_with(['\n', '\r']) {
        patch.push_str(r"\ No newline at end of file");
        patch.push('\n');
    }
    patch
}

fn patch(change: &Value) -> Option<(String, bool)> {
    if let Some(kind @ ("add" | "delete")) = change["kind"]["type"].as_str() {
        return change["diff"]
            .as_str()
            .map(|content| (whole_file(content, kind == "add"), true));
    }
    if let Some(kind @ ("add" | "delete")) = change["type"].as_str()
        && let Some(content) = change["content"].as_str()
    {
        return Some((whole_file(content, kind == "add"), true));
    }
    change["diff"]
        .as_str()
        .or_else(|| change["unified_diff"].as_str())
        .filter(|text| !text.is_empty())
        .map(|text| (text.to_owned(), false))
}

fn append(output: &mut String, part: &str) -> Result<()> {
    ensure!(
        output.len().saturating_add(part.len()).saturating_add(1) <= HistoryFileRequest::MAX_BYTES,
        "recorded file patch exceeds limit"
    );
    if !output.is_empty() {
        output.push('\n');
    }
    output.push_str(part);
    Ok(())
}

fn selected(payload: &Value, index: usize) -> Result<(String, Option<(String, bool)>)> {
    ensure!(
        matches!(payload["type"].as_str(), Some("fileChange" | "FileChange")),
        "history activity is not a file change"
    );
    let activity = project_activity(payload).context("history file activity changed")?;
    let file = activity
        .activity_files
        .get(index)
        .context("history file index changed")?;
    let mut output = String::new();
    let mut complete = false;
    let mut count = 0;
    let mut available = true;
    let mut visit = |path: &str, change: &Value| -> Result<()> {
        let bounded: String = path.chars().take(super::MAX_ACTIVITY_PATH_CHARS).collect();
        if bounded != file.path {
            return Ok(());
        }
        if path != bounded {
            available = false;
            return Ok(());
        }
        count += 1;
        if let Some((text, full)) = patch(change) {
            append(&mut output, &text)?;
            complete = count == 1 && full;
        } else {
            available = false;
        }
        Ok(())
    };
    match &payload["changes"] {
        Value::Array(changes) => {
            for change in changes {
                if let Some(path) = change["path"].as_str() {
                    visit(path, change)?;
                }
            }
        }
        Value::Object(changes) => {
            for (path, change) in changes {
                visit(change["path"].as_str().unwrap_or(path), change)?;
            }
        }
        _ => {}
    }
    Ok((
        file.path.clone(),
        (available && count > 0).then_some((output, complete && count == 1)),
    ))
}

pub(crate) fn read(
    root: &Path,
    session: Session,
    path: PathBuf,
    request: HistoryFileRequest,
    cursor_key: &[u8; 32],
) -> Result<HistoryFilePatch> {
    ensure!(request.validate(), "invalid history file request");
    let mut output = String::new();
    let mut selected_path = None;
    let mut previous = None;
    let mut available = true;
    let mut complete_file = request.sources.len() == 1;
    for source in &request.sources {
        let (offset, payload) =
            checked_record(root, &session, path.clone(), &source.cursor, cursor_key)?;
        ensure!(
            previous.is_none_or(|older| older < offset),
            "history file sources are out of order"
        );
        previous = Some(offset);
        ensure!(
            payload_version(&payload) == source.version,
            "history file version changed"
        );
        let (name, patch) = selected(&payload, source.file_index)?;
        ensure!(
            selected_path.as_ref().is_none_or(|path| path == &name),
            "history file sources do not match"
        );
        selected_path = Some(name);
        if let Some((text, complete)) = patch {
            append(&mut output, &text)?;
            complete_file &= complete;
        } else {
            available = false;
        }
    }
    // Check the same saved record again after assembling a multi-source file.
    let last = request.sources.last().unwrap();
    let (_, payload) = checked_record(root, &session, path, &last.cursor, cursor_key)?;
    ensure!(
        payload_version(&payload) == last.version,
        "history changed while reading a file"
    );
    let mut result = HistoryFilePatch {
        selection: request.selection,
        path: selected_path.unwrap(),
        available,
        complete_file: available && complete_file,
        offset: request.offset,
        next: None,
        text: String::new(),
    };
    if available {
        ensure!(
            request.offset <= output.chars().count(),
            "invalid history file offset"
        );
        let mut chars = output.chars().skip(request.offset);
        result.text = chars.by_ref().take(HistoryFileRequest::CHARS).collect();
        result.next = chars
            .next()
            .map(|_| request.offset + result.text.chars().count());
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use bridge_domain::{HistoryFileSource, Source};
    use serde_json::json;
    use std::{fs, io::Write};

    const KEY: [u8; 32] = [42; 32];

    struct Fixture {
        _temp: tempfile::TempDir,
        root: PathBuf,
        path: PathBuf,
        session: Session,
        page: bridge_domain::HistoryPage,
    }

    impl Fixture {
        fn new(payloads: Vec<Value>) -> Self {
            let temp = tempfile::tempdir().unwrap();
            let root = temp.path().canonicalize().unwrap();
            fs::create_dir(root.join("sessions")).unwrap();
            let path = root.join("sessions/recorded-files.jsonl");
            let id = uuid::Uuid::new_v4();
            let mut file = std::fs::File::create(&path).unwrap();
            for record in std::iter::once(json!({"type":"session_meta","payload":{"id":id}}))
                .chain(std::iter::once(json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"files"}})))
                .chain(payloads.into_iter().map(|payload| if payload["type"]=="event_msg" {payload} else {json!({"type":"response_item","payload":payload})}))
                .chain(std::iter::once(json!({"type":"event_msg","payload":{"type":"task_complete","turn_id":"files"}})))
            { writeln!(file, "{record}").unwrap(); }
            drop(file);
            let session = Session {
                id,
                title: "fixture".into(),
                cwd: root.to_string_lossy().into_owned(),
                source: Source::Cli,
                model_provider: "openai".into(),
                updated_at: 1,
            };
            let page =
                super::super::page(&root, session.clone(), path.clone(), None, 100, &KEY).unwrap();
            Self {
                _temp: temp,
                root,
                path,
                session,
                page,
            }
        }

        fn request(&self, sources: &[(usize, usize)], offset: usize) -> HistoryFileRequest {
            HistoryFileRequest {
                selection: uuid::Uuid::new_v4(),
                offset,
                sources: sources
                    .iter()
                    .map(|&(row, index)| {
                        let row = &self.page.rows[row];
                        HistoryFileSource {
                            cursor: row.cursor.clone(),
                            version: row.version.clone(),
                            file_index: index,
                        }
                    })
                    .collect(),
            }
        }

        fn read(&self, request: HistoryFileRequest) -> Result<HistoryFilePatch> {
            read(
                &self.root,
                self.session.clone(),
                self.path.clone(),
                request,
                &KEY,
            )
        }
    }

    #[test]
    fn native_full_contents_are_not_interpreted_as_patch_syntax() {
        let content = "+literal\n-literal\n@@ -9 +9 @@\n末尾 😀";
        let fixture = Fixture::new(vec![
            json!({"type":"fileChange","status":"completed","metadata":{"secret":"private-metadata"},"changes":[
                {"path":"new.md","kind":{"type":"add"},"diff":content},
                {"path":"old.md","kind":{"type":"delete"},"diff":content},
                {"path":"empty.txt","kind":{"type":"add"},"diff":""}
            ]}),
        ]);
        let serialized = serde_json::to_string(&fixture.page).unwrap();
        assert!(!serialized.contains("private-metadata"));
        assert!(!serialized.contains("+literal"));
        fs::write(fixture.root.join("new.md"), "later workspace contents").unwrap();
        for (index, add) in [(0, true), (1, false)] {
            let result = fixture.read(fixture.request(&[(0, index)], 0)).unwrap();
            assert!(result.available && result.complete_file);
            assert_eq!(result.text, whole_file(content, add));
            assert!(result.next.is_none());
            assert!(!result.text.contains("later workspace"));
        }
        let empty = fixture.read(fixture.request(&[(0, 2)], 0)).unwrap();
        assert_eq!(empty.text, "@@ -0,0 +0,0 @@\n");
        assert!(empty.available && empty.complete_file);
    }

    #[test]
    fn complete_large_saved_contents_continue_at_unicode_offsets() {
        let content = (0..20_000)
            .map(|i| format!("line {i:05} 😀"))
            .collect::<Vec<_>>()
            .join("\n");
        let fixture = Fixture::new(vec![
            json!({"type":"FileChange","changes":{"large.txt":{"type":"add","content":content}}}),
        ]);
        let files = &fixture.page.rows[0]
            .activity
            .as_ref()
            .unwrap()
            .activity_files;
        assert_eq!((files[0].added, files[0].removed), (20_000, 0));
        let mut text = String::new();
        let mut offset = 0;
        loop {
            let result = fixture.read(fixture.request(&[(0, 0)], offset)).unwrap();
            assert_eq!(result.offset, offset);
            assert!(result.text.chars().count() <= HistoryFileRequest::CHARS);
            text.push_str(&result.text);
            match result.next {
                Some(next) => {
                    assert_eq!(next, offset + result.text.chars().count());
                    offset = next;
                }
                None => break,
            }
        }
        assert_eq!(text, whole_file(&content, true));
        assert!(text.contains("+line 19999 😀"));
        let end = text.chars().count();
        assert!(
            fixture
                .read(fixture.request(&[(0, 0)], end))
                .unwrap()
                .text
                .is_empty()
        );
        assert!(fixture.read(fixture.request(&[(0, 0)], end + 1)).is_err());
    }

    #[test]
    fn repeated_recorded_changes_stay_in_order_and_do_not_claim_a_net_file() {
        let first = "@@ -1 +1 @@\n-old\n+middle\n";
        let second = "@@ -1 +1 @@\n-middle\n+new\n";
        let fixture = Fixture::new(vec![
            json!({"type":"fileChange","changes":[{"path":"same.txt","kind":{"type":"update"},"diff":first},{"path":"same.txt","kind":{"type":"update"},"diff":second}]}),
            json!({"type":"fileChange","changes":[{"path":"same.txt","kind":{"type":"delete"},"diff":"new\n"}]}),
        ]);
        let result = fixture.read(fixture.request(&[(0, 0), (1, 0)], 0)).unwrap();
        assert_eq!(
            result.text,
            format!("{first}\n{second}\n{}", whole_file("new\n", false))
        );
        assert!(!result.complete_file);
        assert!(fixture.read(fixture.request(&[(1, 0), (0, 0)], 0)).is_err());
        assert!(fixture.read(fixture.request(&[(0, 0), (0, 0)], 0)).is_err());
    }

    #[test]
    fn file_selection_is_bound_to_unchanged_records_and_one_saved_path() {
        let fixture = Fixture::new(vec![
            json!({"type":"fileChange","changes":[{"path":"one.txt","kind":{"type":"add"},"diff":"one"}]}),
            json!({"type":"fileChange","changes":[{"path":"two.txt","kind":{"type":"add"},"diff":"two"}]}),
        ]);
        assert!(fixture.read(fixture.request(&[(0, 0), (1, 0)], 0)).is_err());
        assert!(fixture.read(fixture.request(&[(0, 1)], 0)).is_err());
        let mut stale = fixture.request(&[(0, 0)], 0);
        stale.sources[0].version = "0".repeat(24);
        assert!(fixture.read(stale).is_err());
        let mut stale = fixture.request(&[(0, 0)], 0);
        stale.sources[0].cursor.push('0');
        assert!(fixture.read(stale).is_err());
        let mut wrong = fixture.session.clone();
        wrong.id = uuid::Uuid::new_v4();
        assert!(
            read(
                &fixture.root,
                wrong,
                fixture.path.clone(),
                fixture.request(&[(0, 0)], 0),
                &KEY
            )
            .is_err()
        );
        let request = fixture.request(&[(0, 0)], 0);
        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(&fixture.path)
            .unwrap();
        writeln!(file, "{{}}").unwrap();
        drop(file);
        assert!(fixture.read(request).is_err());
    }

    #[test]
    fn missing_or_unsettled_file_evidence_never_reads_the_workspace() {
        let fixture = Fixture::new(vec![
            json!({"type":"fileChange","changes":[{"path":"missing.txt","kind":{"type":"update"}}]}),
            json!({"type":"fileChange","status":"failed","changes":[{"path":"failed.txt","kind":{"type":"add"},"diff":"secret"}]}),
            json!({"type":"commandExecution","command":"echo harmless","diff":"secret","changes":[{"path":"bad","content":"secret"}]}),
        ]);
        fs::write(fixture.root.join("missing.txt"), "current private file").unwrap();
        let missing = fixture.read(fixture.request(&[(0, 0)], 0)).unwrap();
        assert!(!missing.available && missing.text.is_empty() && missing.next.is_none());
        assert!(fixture.read(fixture.request(&[(1, 0)], 0)).is_err());
        assert!(fixture.read(fixture.request(&[(2, 0)], 0)).is_err());
        let mut invalid = fixture.request(&[(0, 0)], 0);
        invalid.sources.clear();
        assert!(fixture.read(invalid).is_err());
        let mut invalid = fixture.request(&[(0, 0)], 0);
        invalid.sources = vec![invalid.sources[0].clone(); 129];
        assert!(fixture.read(invalid).is_err());
    }

    #[test]
    fn completion_events_keep_full_saved_files_and_reject_foreign_item_identity() {
        let content = (0..20_000)
            .map(|i| format!("line {i} 😀"))
            .collect::<Vec<_>>()
            .join("\n");
        let fixture = Fixture::new(vec![
            json!({"type":"event_msg","payload":{"type":"item_completed","item":{"type":"FileChange","id":"added","changes":{"a.txt":{"type":"add","content":content}}}}}),
            json!({"type":"event_msg","payload":{"type":"item_completed","turn_id":"foreign","item":{"type":"FileChange","changes":{"wrong-turn":{"type":"add","content":"must-not-read"}}}}}),
            json!({"type":"event_msg","payload":{"type":"item_completed","item":{"type":"FileChange","thread_id":uuid::Uuid::new_v4(),"changes":{"wrong-thread":{"type":"add","content":"must-not-read"}}}}}),
        ]);
        assert_eq!(fixture.page.rows.len(), 1);
        assert_eq!(
            fixture.page.rows[0]
                .activity
                .as_ref()
                .unwrap()
                .activity_files[0]
                .added,
            20_000
        );
        let mut offset = 0;
        let mut text = String::new();
        loop {
            let part = fixture.read(fixture.request(&[(0, 0)], offset)).unwrap();
            text.push_str(&part.text);
            match part.next {
                Some(next) => offset = next,
                None => break,
            }
        }
        assert_eq!(text, whole_file(&content, true));
        assert!(text.contains("+line 19999 😀"));
    }
}
