//! The same native terminal assertions run from Linux and Windows hosts.
use super::Remote;
use anyhow::{Context, Result, ensure};
use bridge_app::RemoteTerminal;
use bridge_domain::terminal::{Action, Directory, Reply};
use std::{fs, path::Path, time::Duration};
use tokio::time::timeout;
use uuid::Uuid;

async fn read_until(channel: &mut dyn RemoteTerminal, text: &str) -> Result<()> {
    timeout(Duration::from_secs(10), async {
        let mut after = 0;
        let mut output = String::new();
        loop {
            let Reply::State(state) = channel
                .request(Action::Read {
                    after,
                    wait_ms: 500,
                })
                .await?
            else {
                anyhow::bail!("wrong terminal output");
            };
            after = state.cursor;
            output.push_str(&state.output);
            if output.contains(text) {
                return Ok(());
            }
            ensure!(state.running, "terminal stopped: {output}");
        }
    })
    .await?
}
pub(super) async fn exercise(
    remote: &Remote,
    thread: Uuid,
    root: &Path,
    remote_root: &str,
    proc_root: &Path,
) -> Result<()> {
    let mut channel = remote.terminal_channel(thread).await?;
    let Reply::Info(info) = channel
        .request(Action::Inspect {
            directory: Directory::Project,
        })
        .await?
    else {
        anyhow::bail!("missing terminal info");
    };
    ensure!(info.cwd == format!("{remote_root}/remote/project"));
    channel
        .request(Action::Open {
            expected: info.target,
            directory: Directory::Project,
            cols: 80,
            rows: 24,
        })
        .await?;
    let input = Action::Input {
        input_id: Uuid::new_v4(),
        data: "printf x >> once; printf 'LOOP_%s\n' ready\r".into(),
    };
    for _ in 0..2 {
        ensure!(matches!(
            channel.request(input.clone()).await?,
            Reply::Accepted
        ));
    }
    read_until(&mut channel, "LOOP_ready").await?;
    assert_eq!(fs::read(root.join("remote/project/once"))?, b"x");
    ensure!(matches!(
        channel
            .request(Action::Resize { cols: 93, rows: 29 })
            .await?,
        Reply::Resized
    ));
    let Reply::Completion(completion) = channel
        .request(Action::Complete {
            text: "cat rep".into(),
            selection_start: 7,
        })
        .await?
    else {
        anyhow::bail!("missing completion");
    };
    ensure!(
        completion
            .candidates
            .iter()
            .any(|c| c.insert_text == "report.md")
    );
    channel.request(Action::Input {input_id:Uuid::new_v4(),data:"stty size > dimensions; (trap '' HUP; exec sleep 120) & printf '%s' $! > child; printf 'CHILD_%s\n' ready\r".into()}).await?;
    read_until(&mut channel, "CHILD_ready").await?;
    assert_eq!(
        fs::read_to_string(root.join("remote/project/dimensions"))?.trim(),
        "29 93"
    );
    let pid = fs::read_to_string(root.join("remote/project/child"))?;
    let identity = process_identity(proc_root, &pid)?.context("background process missing")?;
    channel.close().await?;
    timeout(Duration::from_secs(6), async {
        while process_identity(proc_root, &pid)?.as_ref() == Some(&identity) {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        Ok::<_, anyhow::Error>(())
    })
    .await??;
    ensure!(
        channel
            .request(Action::Read {
                after: 0,
                wait_ms: 0
            })
            .await
            .is_err()
    );
    let mut interrupted = remote.terminal_channel(thread).await?;
    let Reply::Info(info) = interrupted
        .request(Action::Inspect {
            directory: Directory::Project,
        })
        .await?
    else {
        anyhow::bail!("missing interrupted terminal info");
    };
    interrupted
        .request(Action::Open {
            expected: info.target,
            directory: Directory::Project,
            cols: 80,
            rows: 24,
        })
        .await?;
    interrupted.request(Action::Input {input_id:Uuid::new_v4(),data:"(trap '' HUP; exec sleep 120) & printf '%s' $! > interrupted; printf 'DROP_%s\n' ready\r".into()}).await?;
    read_until(&mut interrupted, "DROP_ready").await?;
    let pid = fs::read_to_string(root.join("remote/project/interrupted"))?;
    let identity = process_identity(proc_root, &pid)?.context("interrupted process missing")?;
    drop(interrupted);
    timeout(Duration::from_secs(6), async {
        while process_identity(proc_root, &pid)?.as_ref() == Some(&identity) {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        Ok::<_, anyhow::Error>(())
    })
    .await??;
    exercise_commands(remote, thread, root, remote_root, proc_root).await?;
    Ok(())
}

async fn exercise_commands(
    remote: &Remote,
    thread: Uuid,
    root: &Path,
    remote_root: &str,
    proc_root: &Path,
) -> Result<()> {
    let mut channel = remote.terminal_channel(thread).await?;
    let Reply::Info(info) = channel
        .request(Action::Inspect {
            directory: Directory::Project,
        })
        .await?
    else {
        anyhow::bail!("no command info")
    };
    let Reply::State(mut state) = channel.request(Action::StartCommand { id:Uuid::new_v4(), expected:info.target, directory:Directory::Project, command:"printf x >> command-once; printf '命令🙂\n'; printf 'stderrΩ\n' >&2; /bin/pwd; exit 9".into() }).await? else { anyhow::bail!("no command start") };
    let mut output = state.output.clone();
    timeout(Duration::from_secs(10), async {
        while state.running {
            let Reply::State(next) = channel
                .request(Action::Read {
                    after: state.cursor,
                    wait_ms: 500,
                })
                .await?
            else {
                anyhow::bail!("no command output")
            };
            if next.reset {
                output.clear();
            }
            output.push_str(&next.output);
            state = next;
        }
        Ok::<_, anyhow::Error>(())
    })
    .await??;
    assert_eq!(state.exit_code, Some(9));
    assert!(output.contains("命令🙂"));
    assert!(output.contains("stderrΩ"));
    assert!(output.contains(&format!("{remote_root}/remote/project")));
    assert_eq!(fs::read(root.join("remote/project/command-once"))?, b"x");
    channel.close().await?;
    for ending in ["stop", "close", "drop"] {
        let mut channel = remote.terminal_channel(thread).await?;
        let Reply::Info(info) = channel
            .request(Action::Inspect {
                directory: Directory::Project,
            })
            .await?
        else {
            anyhow::bail!("no command info")
        };
        channel.request(Action::StartCommand { id:Uuid::new_v4(),expected:info.target,directory:Directory::Project,command:"(trap '' HUP; exec /bin/sleep 120) & printf '%s' $! > command-child; printf 'COMMAND_%s\n' ready; wait".into() }).await?;
        read_until(&mut channel, "COMMAND_ready").await?;
        let pid = fs::read_to_string(root.join("remote/project/command-child"))?;
        let identity = process_identity(proc_root, &pid)?.context("missing SSH command child")?;
        match ending {
            "stop" => {
                let Reply::State(state) = channel.request(Action::StopCommand { after: 0 }).await?
                else {
                    anyhow::bail!("missing SSH stop receipt")
                };
                assert!(!state.running);
                assert_eq!(state.message, "已停止");
                channel.close().await?;
            }
            "close" => channel.close().await?,
            _ => drop(channel),
        }
        timeout(Duration::from_secs(6), async {
            while process_identity(proc_root, &pid)?.as_ref() == Some(&identity) {
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
            Ok::<_, anyhow::Error>(())
        })
        .await??;
    }
    Ok(())
}
pub(super) fn process_identity(proc_root: &Path, pid: &str) -> Result<Option<String>> {
    ensure!(
        !pid.is_empty() && pid.bytes().all(|b| b.is_ascii_digit()),
        "invalid child PID"
    );
    let stat = match fs::read_to_string(proc_root.join(pid).join("stat")) {
        Ok(stat) => stat,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    let (_, fields) = stat.rsplit_once(") ").context("invalid process identity")?;
    let fields: Vec<_> = fields.split_whitespace().collect();
    if matches!(fields.first().copied(), Some("Z" | "X")) {
        return Ok(None);
    }
    Ok(Some(
        fields
            .get(19)
            .context("missing process generation")?
            .to_string(),
    ))
}
