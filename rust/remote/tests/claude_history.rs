#![cfg(target_os = "linux")]

use anyhow::{Context, Result, ensure};
use bridge_transport::{
    ClaudePage, ClaudeRead, ClaudeSnapshot, Query, Response, exchange, validate_claude_snapshot,
};
use serde_json::json;
use std::{fs, os::unix::fs::symlink, path::Path, process::Stdio};
use tokio::process::Command;
use uuid::Uuid;

async fn request(profile: &Path, query: Query) -> Result<Response> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_bridge-remote"))
        .arg("--claude-history")
        .current_dir(profile.parent().unwrap())
        .env_clear()
        .env("CLAUDE_CONFIG_DIR", profile)
        .env("PATH", "")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()?;
    let mut input = child.stdout.take().unwrap();
    let mut output = child.stdin.take().unwrap();
    ensure!(matches!(
        exchange(&mut input, &mut output, Query::Hello).await?,
        Response::Hello { .. }
    ));
    let response = exchange(&mut input, &mut output, query).await;
    drop(output);
    let status = child.wait().await?;
    ensure!(response.is_ok() == status.success());
    response
}

async fn read(profile: &Path, target: &str, query: ClaudeRead) -> Result<ClaudeSnapshot> {
    let response = request(
        profile,
        Query::ClaudeRead {
            target: target.into(),
            query: query.clone(),
        },
    )
    .await?;
    let Response::ClaudeRead(snapshot) = response else {
        anyhow::bail!("no Claude history");
    };
    validate_claude_snapshot(&snapshot, target, &query)?;
    ensure!(snapshot.windows_directory.is_none());
    Ok(snapshot)
}

#[tokio::test]
async fn one_shot_reader_binds_profile_target_and_cursor_without_writers() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let profile = temp.path().join("claude profile");
    let project = profile.join("projects/sample");
    fs::create_dir_all(&project)?;
    let native = Uuid::new_v4();
    let log = project.join(format!("{native}.jsonl"));
    let lines = ["first", "second"].map(|text| {
        json!({
            "type":"user", "sessionId":native, "uuid":Uuid::new_v4(), "cwd":"/work",
            "message":{"role":"user", "content":text}, "other":"private metadata"
        })
        .to_string()
    });
    fs::write(&log, lines.join("\n") + "\n")?;
    symlink(&log, project.join(format!("{}.jsonl", Uuid::new_v4())))?;
    let target = "a".repeat(64);
    let mut snapshot = read(&profile, &target, ClaudeRead::List {}).await?;
    let ClaudePage::List(list) = &mut snapshot.page else {
        anyhow::bail!("expected list")
    };
    ensure!(list.sessions.len() == 1 && list.sessions[0].native_id == native);
    let id = list.sessions[0].id.clone();
    list.sessions[0].capabilities.resume = true;
    ensure!(validate_claude_snapshot(&snapshot, &target, &ClaudeRead::List {}).is_err());
    let page = |before| ClaudeRead::History {
        id: id.clone(),
        before,
        limit: 1,
    };
    let snapshot = read(&profile, &target, page(None)).await?;
    let wire = serde_json::to_string(&snapshot)?;
    for hidden in [
        "sessionGuard",
        "profileIdentity",
        "private metadata",
        "claude profile",
    ] {
        ensure!(!wire.contains(hidden));
    }
    let ClaudePage::History {
        messages, history, ..
    } = snapshot.page
    else {
        anyhow::bail!("expected history")
    };
    ensure!(messages.len() == 1 && messages[0].text == "second");
    let cursor = history.before.context("missing cursor")?;
    let older = read(&profile, &target, page(Some(cursor.clone()))).await?;
    ensure!(
        matches!(older.page, ClaudePage::History { messages, .. } if messages.len() == 1 && messages[0].text == "first")
    );
    ensure!(read(&profile, &"b".repeat(64), page(None)).await.is_err());
    let sync = |before| ClaudeRead::Sync {
        id: id.clone(),
        before,
        limit: 1,
    };
    let latest = read(&profile, &target, sync(None)).await?;
    let wire = serde_json::to_string(&latest)?;
    ensure!(!wire.contains("sessionGuard") && !wire.contains("private metadata"));
    let ClaudePage::Sync(latest) = latest.page else {
        anyhow::bail!("expected sync page")
    };
    ensure!(latest.rows.len() == 1 && latest.rows[0].text == "second");
    let sync_cursor = latest.history.before.context("missing sync cursor")?;
    let reply = Uuid::new_v4();
    let answer = json!({"type":"assistant","sessionId":native,"uuid":reply,
        "message":{"role":"assistant","content":"answer","stop_reason":"end_turn"}});
    let duration = json!({"type":"system","subtype":"turn_duration","parentUuid":reply,
        "sessionId":native,"timestamp":"2026-01-01T00:02:05Z","durationMs":125000});
    fs::write(
        &log,
        format!("{}\n{answer}\n{duration}\n", lines.join("\n")),
    )?;
    let mut timed = read(&profile, &target, page(None)).await?;
    let ClaudePage::History { messages, .. } = &mut timed.page else {
        anyhow::bail!("expected timed history")
    };
    ensure!(messages[0].turn_started_at == Some(1_767_225_600_000));
    ensure!(messages[0].turn_completed_at == Some(1_767_225_725_000));
    messages[0].turn_completed_at = None;
    ensure!(validate_claude_snapshot(&timed, &target, &page(None)).is_err());
    let mut timed = read(&profile, &target, sync(None)).await?;
    let ClaudePage::Sync(detail) = &mut timed.page else {
        anyhow::bail!("expected timed sync page")
    };
    let response = detail.rows.last_mut().context("missing answer")?;
    ensure!(response.completed && response.turn_completed_at == Some(1_767_225_725_000));
    response.turn_started_at = Some(1_767_225_725_001);
    ensure!(validate_claude_snapshot(&timed, &target, &sync(None)).is_err());
    ensure!(read(&profile, &target, page(Some(cursor))).await.is_err());
    ensure!(matches!(
        read(&profile, &target, sync(Some(sync_cursor))).await?.page,
        ClaudePage::Changed
    ));
    fs::write(
        &log,
        lines[0].replace(&native.to_string(), &Uuid::new_v4().to_string()),
    )?;
    ensure!(read(&profile, &target, page(None)).await.is_err());
    ensure!(read(&profile, &target, sync(None)).await.is_err());
    ensure!(
        matches!(read(&profile, &target, ClaudeRead::List {}).await?.page, ClaudePage::List(list) if list.sessions.is_empty())
    );
    fs::rename(&profile, temp.path().join("old"))?;
    fs::create_dir_all(&project)?;
    fs::write(&log, lines.join("\n"))?;
    ensure!(read(&profile, &target, page(None)).await.is_err());
    let current = read(&profile, &target, ClaudeRead::List {}).await?;
    ensure!(current.origin != snapshot.origin);
    ensure!(
        request(
            &profile,
            Query::Stop {
                thread: native,
                turn: "turn".into(),
                request: Uuid::new_v4()
            }
        )
        .await
        .is_err()
    );
    ensure!(fs::read_dir(temp.path())?.count() == 2 && fs::read_dir(profile)?.count() == 1);
    Ok(())
}
