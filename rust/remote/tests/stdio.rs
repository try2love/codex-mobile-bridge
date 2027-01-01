use anyhow::{Result, ensure};
use bridge_domain::Search;
use bridge_transport::{Query, Response, exchange};
use rusqlite::{Connection, params};
use std::{fs, path::Path, process::Stdio, time::Duration};
use tokio::{io::AsyncWriteExt, process::Command, time::timeout};

fn helper_command(home: &Path, codex_home: &Path, helper_cache: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_bridge-remote"));
    command
        .env("PATH", "")
        .env("HOME", home)
        .env("CODEX_HOME", codex_home)
        .env("BRIDGE_HELPER_CACHE", helper_cache)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .kill_on_drop(true);
    command
}

async fn query_helper(
    home: &Path,
    codex_home: &Path,
    helper_cache: &Path,
    query: bridge_transport::Query,
) -> Result<Response> {
    let mut child = helper_command(home, codex_home, helper_cache).spawn()?;
    let mut input = child.stdout.take().unwrap();
    let mut output = child.stdin.take().unwrap();
    let response = exchange(&mut input, &mut output, query).await?;
    drop(output);
    ensure!(
        timeout(Duration::from_secs(5), child.wait())
            .await??
            .success(),
        "helper process failed"
    );
    Ok(response)
}

#[tokio::test]
async fn helper_reads_only_the_selected_home_without_interpreters() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    let home = root.join("user-home");
    let codex_home = root.join("codex-home");
    let helper_cache = home.join(".cache/codex-mobile-bridge/").join(format!(
        "{}-{}",
        env!("CARGO_PKG_VERSION"),
        "a1".repeat(32)
    ));
    fs::create_dir_all(&home)?;
    fs::create_dir_all(helper_cache.parent().unwrap())?;
    fs::create_dir_all(codex_home.join("sessions"))?;
    let file = codex_home.join("sessions/fixture.jsonl");
    let id = "00000000-0000-4000-8000-000000000100";
    let records = [
        serde_json::json!({"type":"session_meta","payload":{"id":id}}),
        serde_json::json!({"type":"turn_context","payload":{"turn_id":"turn-1"}}),
        serde_json::json!({"type":"response_item","payload":{"type":"message","id":"user-1","role":"user","content":[{"type":"input_text","text":"Prompt 1"}]}}),
        serde_json::json!({"type":"response_item","payload":{"type":"message","id":"assistant-1","role":"assistant","content":[{"type":"output_text","text":"Hello"}]}}),
        serde_json::json!({"type":"turn_context","payload":{"turn_id":"turn-2"}}),
        serde_json::json!({"type":"response_item","payload":{"type":"message","id":"user-2","role":"user","content":[{"type":"input_text","text":"Prompt 2"}]}}),
        serde_json::json!({"type":"response_item","payload":{"type":"message","id":"assistant-2","role":"assistant","content":[{"type":"output_text","text":"World"}]}}),
    ];
    fs::write(&file, records.map(|row| row.to_string()).join("\n"))?;
    let db = Connection::open(codex_home.join("state_5.sqlite"))?;
    db.execute_batch("CREATE TABLE threads(id TEXT,title TEXT,cwd TEXT,updated_at INTEGER,archived INTEGER,source TEXT,rollout_path TEXT);")?;
    db.execute(
        "INSERT INTO threads VALUES(?1,'sample','/fixture',42,0,'cli',?2)",
        params![id, file.to_str()],
    )?;
    assert!(matches!(
        query_helper(&home, &codex_home, &helper_cache, Query::Hello).await?,
        Response::Hello { .. }
    ));
    let Response::List(page) = query_helper(
        &home,
        &codex_home,
        &helper_cache,
        Query::List(Search::default()),
    )
    .await?
    else {
        panic!("expected session list")
    };
    assert_eq!(page.sessions.len(), 1);
    let thread = page.sessions[0].id;
    assert_eq!(thread.to_string(), id);
    let Response::History(history) = query_helper(
        &home,
        &codex_home,
        &helper_cache,
        Query::History { thread, limit: 10 },
    )
    .await?
    else {
        panic!("expected history")
    };
    assert_eq!(history.turns.last().unwrap().items.len(), 2);
    let Response::HistoryPage(page) = query_helper(
        &home,
        &codex_home,
        &helper_cache,
        Query::HistoryPage {
            thread,
            before: None,
            limit: 1,
        },
    )
    .await?
    else {
        panic!("expected history page")
    };
    assert_eq!(page.rows.len(), 1);
    assert_eq!(page.rows[0].id, "assistant-2");
    assert_eq!(page.rows[0].text, "World");
    assert!(page.has_more);
    let before = page.before.clone().unwrap();
    let row = page.rows[0].clone();
    let Response::HistoryPage(older) = query_helper(
        &home,
        &codex_home,
        &helper_cache,
        Query::HistoryPage {
            thread,
            before: Some(before),
            limit: 1,
        },
    )
    .await?
    else {
        panic!("expected older history page")
    };
    assert_eq!(older.rows.len(), 1);
    assert_eq!(older.rows[0].id, "user-2");
    let Response::HistoryDetail(detail) = query_helper(
        &home,
        &codex_home,
        &helper_cache,
        Query::HistoryDetail {
            thread,
            key: row.cursor.clone(),
            version: row.version.clone(),
            offset: 0,
        },
    )
    .await?
    else {
        panic!("expected history details")
    };
    assert_eq!(detail.key, row.key);
    assert_eq!(detail.text, "World");
    assert!(helper_cache.join("history/cursor.key").is_file());
    assert!(!codex_home.join(".cache").exists());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(helper_cache.join("history/cursor.key"))?
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
        assert_eq!(
            fs::metadata(helper_cache.join("history"))?
                .permissions()
                .mode()
                & 0o777,
            0o700
        );
    }
    // A later helper process must honor the same signed file selection without
    // a Python/Node interpreter or a workspace file to reconstruct its contents.
    let contents = "😀saved".repeat(4_000);
    let mut saved = fs::OpenOptions::new().append(true).open(&file)?;
    use std::io::Write;
    writeln!(
        saved,
        "\n{}",
        serde_json::json!({"type":"response_item","payload":{"type":"fileChange","status":"completed","metadata":{"secret":"private"},"changes":[{"path":"saved.rs","kind":{"type":"add"},"diff":contents}]}})
    )?;
    drop(saved);
    let Response::HistoryPage(files) = query_helper(
        &home,
        &codex_home,
        &helper_cache,
        Query::HistoryPage {
            thread,
            before: None,
            limit: 100,
        },
    )
    .await?
    else {
        panic!("expected file history")
    };
    let file_row = files
        .rows
        .iter()
        .find(|row| {
            row.activity
                .as_ref()
                .is_some_and(|activity| activity.kind == "fileChange")
        })
        .unwrap();
    let request = bridge_domain::HistoryFileRequest {
        selection: uuid::Uuid::new_v4(),
        offset: 0,
        sources: vec![bridge_domain::HistoryFileSource {
            cursor: file_row.cursor.clone(),
            version: file_row.version.clone(),
            file_index: 0,
        }],
    };
    let Response::HistoryFilePatch(first) = query_helper(
        &home,
        &codex_home,
        &helper_cache,
        Query::HistoryFilePatch {
            thread,
            request: request.clone(),
        },
    )
    .await?
    else {
        panic!("expected saved file patch")
    };
    assert!(first.available && first.complete_file);
    assert_eq!(first.selection, request.selection);
    assert_eq!(first.path, "saved.rs");
    assert_eq!(first.next, Some(16_000));
    let mut next = request.clone();
    next.offset = 16_000;
    let Response::HistoryFilePatch(tail) = query_helper(
        &home,
        &codex_home,
        &helper_cache,
        Query::HistoryFilePatch {
            thread,
            request: next,
        },
    )
    .await?
    else {
        panic!("expected saved file continuation")
    };
    assert!(tail.next.is_none());
    assert_eq!(tail.offset, 16_000);
    assert_eq!(
        first.text + &tail.text,
        format!("@@ -0,0 +1,1 @@\n+{contents}\n\\ No newline at end of file\n")
    );
    let mut invalid = request;
    invalid.sources[0].version = "0".repeat(24);
    assert!(matches!(
        query_helper(
            &home,
            &codex_home,
            &helper_cache,
            Query::HistoryFilePatch {
                thread,
                request: invalid
            }
        )
        .await?,
        Response::Unavailable
    ));
    let outside = codex_home.join("outside.jsonl");
    fs::copy(file, &outside)?;
    db.execute("UPDATE threads SET rollout_path=?1", [outside.to_str()])?;
    assert!(matches!(
        query_helper(
            &home,
            &codex_home,
            &helper_cache,
            Query::History { thread, limit: 10 },
        )
        .await?,
        Response::Unavailable
    ));
    let mut child = helper_command(&home, &codex_home, &helper_cache).spawn()?;
    let mut output = child.stdin.take().unwrap();
    output.write_u32(65_537).await?;
    drop(output);
    assert!(
        !timeout(Duration::from_secs(5), child.wait())
            .await??
            .success()
    );
    Ok(())
}
