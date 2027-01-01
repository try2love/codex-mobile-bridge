#![cfg(target_os = "linux")]
#[path = "terminal/command.rs"]
mod command;
#[path = "terminal/ssh.rs"]
mod ssh;
use anyhow::{Context, Result, ensure};
use bridge_domain::terminal::{Action, Directory, Reply};
use bridge_transport::{Query, Response, exchange};
use rusqlite::{Connection, params};
use serde_json::{Value, json};
use std::{fs, path::Path, process::Stdio, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::{Child, Command},
    time::timeout,
};
use uuid::Uuid;

fn seed(root: &Path) -> Result<(Uuid, Connection)> {
    fs::create_dir_all(root.join("home/sessions"))?;
    fs::create_dir_all(root.join("project"))?;
    fs::write(root.join("project/report.md"), "fixture")?;
    let thread = Uuid::new_v4();
    let rollout = root.join("home/sessions/fixture.jsonl");
    fs::write(&rollout,json!({"type":"session_meta","payload":{"id":thread,"cwd":root.join("project"),"source":"cli"}}).to_string())?;
    let db = Connection::open(root.join("home/state_5.sqlite"))?;
    db.execute_batch("CREATE TABLE threads(id TEXT,title TEXT,cwd TEXT,updated_at INTEGER,archived INTEGER,source TEXT,rollout_path TEXT,model_provider TEXT);")?;
    db.execute(
        "INSERT INTO threads VALUES(?1,'terminal',?2,42,0,'cli',?3,'openai')",
        params![
            thread.to_string(),
            root.join("project").to_str(),
            rollout.to_str()
        ],
    )?;
    Ok((thread, db))
}
async fn spawn(root: &Path) -> Result<Child> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_bridge-remote"))
        .arg("--terminal")
        .env_clear()
        .env("PATH", "")
        .env("HOME", root)
        .env("CODEX_HOME", root.join("home"))
        .env("HISTFILE", "/dev/null")
        .env("TERM", "xterm-256color")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()?;
    ensure!(matches!(
        exchange(
            child.stdout.as_mut().unwrap(),
            child.stdin.as_mut().unwrap(),
            Query::Hello
        )
        .await?,
        Response::Hello { .. }
    ));
    Ok(child)
}
async fn action(child: &mut Child, thread: Uuid, action: Action) -> Result<Reply> {
    let id = Uuid::new_v4();
    let bytes = serde_json::to_vec(
        &json!({"version":16,"id":id,"body":{"thread":thread,"action":action}}),
    )?;
    let input = child.stdin.as_mut().context("no input")?;
    input.write_u32(bytes.len() as u32).await?;
    input.write_all(&bytes).await?;
    input.flush().await?;
    timeout(Duration::from_secs(10), async {
        let output = child.stdout.as_mut().unwrap();
        let size = output.read_u32().await?;
        ensure!(size <= 2 * 1024 * 1024);
        let mut bytes = vec![0; size as usize];
        output.read_exact(&mut bytes).await?;
        let frame: Value = serde_json::from_slice(&bytes)?;
        ensure!(
            frame["version"] == 16
                && frame["id"] == id.to_string()
                && frame["body"]["thread"] == thread.to_string()
        );
        Ok(serde_json::from_value(frame["body"]["reply"].clone())?)
    })
    .await?
}
async fn until(child: &mut Child, thread: Uuid, text: &str) -> Result<String> {
    timeout(Duration::from_secs(10), async {
        let mut cursor = 0;
        let mut output = String::new();
        loop {
            let Reply::State(state) = action(
                child,
                thread,
                Action::Read {
                    after: cursor,
                    wait_ms: 500,
                },
            )
            .await?
            else {
                anyhow::bail!("wrong reply")
            };
            cursor = state.cursor;
            output.push_str(&state.output);
            if output.contains(text) {
                return Ok(output);
            }
            ensure!(state.running, "{output}");
        }
    })
    .await?
}

#[tokio::test]
async fn terminal_uses_native_pty_exact_input_receipts_and_stdin_cleanup() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    let (thread, _db) = seed(root)?;
    let mut child = spawn(root).await?;
    let Reply::Info(info) = action(
        &mut child,
        thread,
        Action::Inspect {
            directory: Directory::Project,
        },
    )
    .await?
    else {
        anyhow::bail!("no info")
    };
    assert_eq!(info.cwd, root.join("project").to_str().unwrap());
    let Reply::State(state) = action(
        &mut child,
        thread,
        Action::Open {
            expected: info.target,
            directory: Directory::Project,
            cols: 92,
            rows: 31,
        },
    )
    .await?
    else {
        anyhow::bail!("no open")
    };
    assert!(state.running);
    let Reply::Completion(completion) = action(
        &mut child,
        thread,
        Action::Complete {
            text: "cat rep".into(),
            selection_start: 7,
        },
    )
    .await?
    else {
        anyhow::bail!("no completion")
    };
    assert!(completion.candidates.iter().any(|r| r.label == "report.md"));
    assert!(matches!(
        action(
            &mut child,
            thread,
            Action::Resize {
                cols: 111,
                rows: 37
            }
        )
        .await?,
        Reply::Resized
    ));
    let input = Uuid::new_v4();
    let text="printf 'ok\n' >> count; printf '%s' $$ > shell-pid; printf '中文🙂'; pwd; printf 'NATIVE_%s\n' READY\n".to_owned();
    for _ in 0..2 {
        assert!(matches!(
            action(
                &mut child,
                thread,
                Action::Input {
                    input_id: input,
                    data: text.clone()
                }
            )
            .await?,
            Reply::Accepted
        ));
    }
    let output = until(&mut child, thread, "NATIVE_READY").await?;
    assert!(output.contains("中文🙂"), "{output}");
    assert_eq!(fs::read_to_string(root.join("project/count"))?, "ok\n");
    let pid = fs::read_to_string(root.join("project/shell-pid"))?.parse::<i32>()?;
    drop(child.stdin.take());
    assert!(
        timeout(Duration::from_secs(6), child.wait())
            .await??
            .success()
    );
    assert_eq!(unsafe { libc::kill(pid, 0) }, -1);
    Ok(())
}

#[tokio::test]
async fn terminal_rechecks_thread_source_and_rejects_old_protocol_before_open() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    let (thread, db) = seed(root)?;
    let mut child = spawn(root).await?;
    let Reply::Info(info) = action(
        &mut child,
        thread,
        Action::Inspect {
            directory: Directory::Project,
        },
    )
    .await?
    else {
        anyhow::bail!("no info")
    };
    db.execute("UPDATE threads SET source='app'", [])?;
    assert!(
        action(
            &mut child,
            thread,
            Action::Open {
                expected: info.target,
                directory: Directory::Project,
                cols: 80,
                rows: 24
            }
        )
        .await
        .is_err()
    );
    drop(child.stdin.take());
    assert!(
        !timeout(Duration::from_secs(6), child.wait())
            .await??
            .success()
    );
    let mut old = Command::new(env!("CARGO_BIN_EXE_bridge-remote"))
        .arg("--terminal")
        .env("CODEX_HOME", root.join("home"))
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()?;
    let bytes =
        serde_json::to_vec(&json!({"version":15,"id":Uuid::new_v4(),"body":{"kind":"hello"}}))?;
    old.stdin
        .as_mut()
        .unwrap()
        .write_u32(bytes.len() as u32)
        .await?;
    old.stdin.as_mut().unwrap().write_all(&bytes).await?;
    drop(old.stdin.take());
    assert!(
        !timeout(Duration::from_secs(5), old.wait())
            .await??
            .success()
    );
    Ok(())
}
