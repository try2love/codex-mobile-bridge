//! The SSH pipe owns one native terminal. No listener or Python loader.
use anyhow::{Context, Result, ensure};
use bridge_codex::Codex;
use bridge_domain::{
    CanonicalPath, PathFlavor, ThreadProvenance,
    terminal::{Action, Directory, Info, Reply},
};
use bridge_platform::{
    LocalDirectoryIdentity,
    terminal::{Login, executable, login},
    verified_path::directory_identity,
};
use bridge_providers::terminals::{command::Commands, pty::Session as Pty};
use std::{path::PathBuf, sync::Arc, time::Duration};
use uuid::Uuid;

enum Session {
    Pty(Arc<Pty>),
    Command { commands: Commands, id: Uuid },
}
struct Live {
    session: Session,
    target: ThreadProvenance,
    cwd: PathBuf,
    directory: LocalDirectoryIdentity,
    shell: String,
}
impl Drop for Live {
    fn drop(&mut self) {
        if let Session::Pty(session) = &self.session {
            session.cancel();
        }
    }
}
impl Live {
    async fn close(&self) {
        match &self.session {
            Session::Pty(session) => session.close().await,
            Session::Command { commands, .. } => commands.shutdown().await,
        }
    }
    fn command_state(&self, mut value: serde_json::Value) -> Result<Reply> {
        value["cwd"] = serde_json::json!(self.cwd);
        value["shell"] = serde_json::json!(self.shell);
        Ok(Reply::State(serde_json::from_value(value)?))
    }
}

struct Server {
    codex: Codex,
    live: Option<Live>,
    opened: bool,
}
impl Server {
    async fn target(&self, thread: Uuid) -> Result<ThreadProvenance> {
        let mut rows = tokio::time::timeout(
            Duration::from_secs(5),
            self.codex.activity_sessions(vec![thread]),
        )
        .await??;
        let row = rows.pop().context("missing terminal thread")?;
        ensure!(rows.is_empty() && row.id == thread);
        let target = ThreadProvenance {
            thread_id: thread,
            source: row.source,
            provider: row.model_provider,
            cwd: CanonicalPath::new(row.cwd, PathFlavor::Posix)?,
        };
        target.validate_for_attach()?;
        Ok(target)
    }
    async fn inspect(
        &self,
        thread: Uuid,
        directory: Directory,
    ) -> Result<(ThreadProvenance, Login, PathBuf)> {
        let target = self.target(thread).await?;
        let account = login()?;
        let root = match directory {
            Directory::Project => PathBuf::from(target.cwd.as_str()),
            Directory::Home => account.home.clone(),
        };
        ensure!(
            root.is_absolute() && root.is_dir() && executable(&root),
            "terminal directory unavailable"
        );
        let root = PathBuf::from(directory_identity(&root)?.canonical_path);
        Ok((target, account, root))
    }
    async fn handle(&mut self, thread: Uuid, action: Action) -> Result<Reply> {
        if let Action::Inspect { directory } = action {
            let (target, account, cwd) = self.inspect(thread, directory).await?;
            return Ok(Reply::Info(Info {
                target,
                cwd: cwd.to_str().context("invalid directory")?.into(),
                shell: account.shell.to_str().context("invalid shell")?.into(),
            }));
        }
        if let Action::Open {
            expected,
            directory,
            cols,
            rows,
        } = action
        {
            ensure!(!self.opened, "terminal already opened");
            self.opened = true;
            let (target, account, cwd) = self.inspect(thread, directory).await?;
            ensure!(target == expected, "terminal target changed");
            let pinned = directory_identity(&cwd)?;
            ensure!(self.target(thread).await? == target);
            let shell = account.shell.to_str().context("invalid shell")?.to_owned();
            let session = Pty::open(account, cwd.clone(), cols, rows)?;
            self.live = Some(Live {
                session: Session::Pty(session.clone()),
                target,
                cwd,
                directory: pinned,
                shell,
            });
            return Ok(Reply::State(session.read(0, 0).await?));
        }
        if let Action::StartCommand {
            id,
            expected,
            directory,
            command,
        } = action
        {
            ensure!(!self.opened, "terminal already opened");
            self.opened = true;
            let (target, account, cwd) = self.inspect(thread, directory).await?;
            ensure!(target == expected, "terminal target changed");
            let pinned = directory_identity(&cwd)?;
            ensure!(self.target(thread).await? == target);
            let shell = account.shell.to_str().context("invalid shell")?.to_owned();
            let commands = Commands::with_shell(account.shell);
            let initial = commands
                .start("ssh", thread, id, &cwd, &command, |_| true)
                .await?;
            let live = Live {
                session: Session::Command { commands, id },
                target,
                cwd,
                directory: pinned,
                shell,
            };
            let reply = live.command_state(initial)?;
            self.live = Some(live);
            return Ok(reply);
        }
        let current = self.target(thread).await?;
        let live = self.live.as_ref().context("terminal not open")?;
        ensure!(
            current == live.target && directory_identity(&live.cwd)? == live.directory,
            "terminal target changed"
        );
        if matches!(action, Action::Close) {
            live.close().await;
            return Ok(Reply::Closed);
        }
        match &live.session {
            Session::Pty(session) => match action {
                Action::Read { after, wait_ms } => {
                    Ok(Reply::State(session.read(after, wait_ms).await?))
                }
                action => session.execute(action).await,
            },
            Session::Command { commands, id } => {
                let value = match action {
                    Action::Read { after, wait_ms } => {
                        commands
                            .read("ssh", thread, *id, after, u64::from(wait_ms))
                            .await?
                    }
                    Action::StopCommand { after } => {
                        commands.stop("ssh", thread, *id).await?;
                        commands.read("ssh", thread, *id, after, 0).await?
                    }
                    _ => anyhow::bail!("not a command terminal operation"),
                };
                live.command_state(value)
            }
        }
    }
}

pub async fn serve() -> Result<()> {
    ensure!(
        std::env::args_os().count() == 2,
        "invalid terminal arguments"
    );
    let home = std::env::var_os("CODEX_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|p| PathBuf::from(p).join(".codex")))
        .context("missing Codex home")?;
    let mut server = Server {
        codex: Codex::new(home),
        live: None,
        opened: false,
    };
    let result = bridge_transport::serve_terminal(
        tokio::io::stdin(),
        tokio::io::stdout(),
        async |thread, action| server.handle(thread, action).await,
    )
    .await;
    if let Some(live) = server.live.take() {
        live.close().await;
    }
    result
}
