use super::*;
use bridge_domain::terminal::{Info, State};

async fn inspect(child: &mut Child, thread: Uuid, directory: Directory) -> Result<Info> {
    let Reply::Info(info) = action(child, thread, Action::Inspect { directory }).await? else {
        anyhow::bail!("no command info")
    };
    Ok(info)
}
async fn finish(child: &mut Child, thread: Uuid, mut state: State) -> Result<(String, State)> {
    timeout(Duration::from_secs(10), async {
        let mut output = state.output.clone();
        while state.running {
            let Reply::State(next) = action(
                child,
                thread,
                Action::Read {
                    after: state.cursor,
                    wait_ms: 500,
                },
            )
            .await?
            else {
                anyhow::bail!("no command state")
            };
            if next.reset {
                output.clear();
            }
            output.push_str(&next.output);
            state = next;
        }
        Ok((output, state))
    })
    .await?
}

#[tokio::test]
async fn command_uses_native_project_stdout_stderr_unicode_and_exit_status() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    let (thread, _db) = seed(root)?;
    let mut child = spawn(root).await?;
    let info = inspect(&mut child, thread, Directory::Project).await?;
    let start = Action::StartCommand {
        id: Uuid::new_v4(),
        expected: info.target,
        directory: Directory::Project,
        command: "printf x >> once; printf '中文🙂\n'; printf 'stderrΩ\n' >&2; /bin/pwd; exit 7"
            .into(),
    };
    let Reply::State(initial) = action(&mut child, thread, start.clone()).await? else {
        anyhow::bail!("no command start")
    };
    let (output, state) = finish(&mut child, thread, initial).await?;
    assert!(output.contains("中文🙂\n"), "{output}");
    assert!(output.contains("stderrΩ\n"), "{output}");
    assert!(
        output.contains(root.join("project").to_str().unwrap()),
        "{output}"
    );
    assert_eq!(state.cursor, output.chars().count() as u64);
    assert_eq!(state.exit_code, Some(7));
    assert_eq!(fs::read(root.join("project/once"))?, b"x");
    assert!(action(&mut child, thread, start).await.is_err());
    drop(child.stdin.take());
    assert!(
        !timeout(Duration::from_secs(6), child.wait())
            .await??
            .success()
    );
    assert_eq!(fs::read(root.join("project/once"))?, b"x");
    Ok(())
}

#[tokio::test]
async fn command_home_is_resolved_by_the_target_user() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let (thread, _db) = seed(temp.path())?;
    let mut child = spawn(temp.path()).await?;
    let info = inspect(&mut child, thread, Directory::Home).await?;
    let Reply::State(initial) = action(
        &mut child,
        thread,
        Action::StartCommand {
            id: Uuid::new_v4(),
            expected: info.target,
            directory: Directory::Home,
            command: "/bin/pwd".into(),
        },
    )
    .await?
    else {
        anyhow::bail!("no home command")
    };
    let (output, state) = finish(&mut child, thread, initial).await?;
    assert_eq!(output.trim(), info.cwd);
    assert_eq!(state.exit_code, Some(0));
    assert_eq!(
        info.cwd,
        bridge_platform::terminal::login()?.home.to_str().unwrap()
    );
    drop(child.stdin.take());
    assert!(
        timeout(Duration::from_secs(6), child.wait())
            .await??
            .success()
    );
    Ok(())
}

#[tokio::test]
async fn command_stop_stdin_and_target_changes_collect_the_owned_process_group() -> Result<()> {
    for reason in ["stop", "stdin", "target"] {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        let (thread, db) = seed(root)?;
        let mut child = spawn(root).await?;
        let info = inspect(&mut child, thread, Directory::Project).await?;
        let start=Action::StartCommand { id:Uuid::new_v4(),expected:info.target,directory:Directory::Project,command:"printf x >> once; (trap '' HUP; exec /bin/sleep 120) & printf '%s' $! > child-pid; printf 'COMMAND_%s\n' ready; wait".into() };
        assert!(matches!(
            action(&mut child, thread, start).await?,
            Reply::State(_)
        ));
        until(&mut child, thread, "COMMAND_ready").await?;
        let pid = fs::read_to_string(root.join("project/child-pid"))?;
        let identity = super::ssh::process_identity(&pid).context("missing command child")?;
        if reason == "stop" {
            let Reply::State(stopped) =
                action(&mut child, thread, Action::StopCommand { after: 0 }).await?
            else {
                anyhow::bail!("no stop result")
            };
            assert!(!stopped.running);
            assert_eq!(stopped.message, "已停止");
            assert!(stopped.output.contains("COMMAND_ready"));
        } else if reason == "target" {
            db.execute("UPDATE threads SET source='app'", [])?;
            assert!(
                action(
                    &mut child,
                    thread,
                    Action::Read {
                        after: 0,
                        wait_ms: 0
                    }
                )
                .await
                .is_err()
            );
        }
        drop(child.stdin.take());
        assert_eq!(
            timeout(Duration::from_secs(6), child.wait())
                .await??
                .success(),
            reason != "target"
        );
        timeout(Duration::from_secs(5), async {
            while super::ssh::process_identity(&pid).as_ref() == Some(&identity) {
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        })
        .await?;
        assert_eq!(fs::read(root.join("project/once"))?, b"x");
    }
    Ok(())
}
