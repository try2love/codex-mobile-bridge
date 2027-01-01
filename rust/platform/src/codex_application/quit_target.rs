//! A complete, same-user App generation, including its own bundled writers.
use super::*;
use crate::process_snapshot::{processes_with_parents, verified_command, verified_launch};
use crate::{CodexSocketOwner, HostedProcess, inspect_hosted_process};
use sha2::{Digest, Sha256};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CodexDesktopQuitTarget {
    pub(crate) application: PathBuf,
    pub(crate) home: LocalDirectoryIdentity,
    pub(crate) main: u32,
    pub(crate) processes: Vec<HostedProcess>,
    commands: Vec<[u8; 32]>,
}

fn related(main: u32, processes: &[HostedProcess]) -> bool {
    processes.iter().all(|member| {
        let mut current = member;
        for _ in 0..processes.len() {
            if current.process.pid == main {
                return true;
            }
            let Some(parent) = processes
                .iter()
                .find(|p| p.process.pid == current.parent_pid)
            else {
                return false;
            };
            if parent.process.creation_time_100ns > current.process.creation_time_100ns {
                return false;
            }
            current = parent;
        }
        false
    })
}

fn verify_home(process: &crate::ProcessSnapshot, home: &Path) -> Result<()> {
    let owner = CodexSocketOwner {
        pid: process.pid,
        creation_token: process.creation_time_100ns.to_string(),
        image: process
            .image_path
            .canonicalize()?
            .to_str()
            .context(CHANGED)?
            .into(),
        user_identity: format!("sid:{}", process.user_sid),
    };
    let environment = crate::read_verified_codex_environment(
        &owner,
        &[
            "CODEX_HOME".into(),
            "CODEX_SQLITE_HOME".into(),
            "USERPROFILE".into(),
        ],
    )?;
    let selected = match environment.get("CODEX_HOME") {
        Some(value) if !value.is_empty() => PathBuf::from(value),
        _ => PathBuf::from(environment.get("USERPROFILE").context(CHANGED)?).join(".codex"),
    };
    let expected = verified_path::directory_identity(home)?;
    ensure!(
        verified_path::directory_identity(&selected)? == expected,
        CHANGED
    );
    if let Some(sqlite) = environment
        .get("CODEX_SQLITE_HOME")
        .filter(|value| !value.is_empty())
    {
        ensure!(
            verified_path::directory_identity(Path::new(sqlite))? == expected,
            CHANGED
        );
    }
    Ok(())
}

impl CodexDesktopApplication {
    pub fn quit_target(&self, home: &Path) -> Result<Option<CodexDesktopQuitTarget>> {
        self.verify()?;
        let apps = processes_with_parents(&self.application)?;
        if apps.is_empty() {
            return Ok(None);
        }
        let user = crate::current_hosted_process()?.user_sid;
        let mut main = None;
        let mut processes = Vec::new();
        let mut commands = Vec::new();
        for (process, _) in apps {
            ensure!(process.user_sid == user, CHANGED);
            let (command, child) = verified_launch(&process)?;
            if !child {
                ensure!(main.replace(process.pid).is_none(), CHANGED);
                verify_home(&process, home)?;
            }
            processes.push(inspect_hosted_process(process.pid)?);
            ensure!(
                processes.last().map(|p| &p.process) == Some(&process),
                CHANGED
            );
            commands.push(command);
        }
        let main = main.context(CHANGED)?;
        for (process, _) in processes_with_parents(&self.native)? {
            ensure!(process.user_sid == user, CHANGED);
            verify_home(&process, home)?;
            commands.push(Sha256::digest(verified_command(&process)?.as_bytes()).into());
            processes.push(inspect_hosted_process(process.pid)?);
            ensure!(
                processes.last().map(|p| &p.process) == Some(&process),
                CHANGED
            );
        }
        ensure!(related(main, &processes), CHANGED);
        self.verify()?;
        Ok(Some(CodexDesktopQuitTarget {
            application: self.application.clone(),
            home: verified_path::directory_identity(home)?,
            main,
            processes,
            commands,
        }))
    }
}

impl CodexDesktopQuitTarget {
    pub fn main_process(&self) -> &crate::ProcessSnapshot {
        &self
            .processes
            .iter()
            .find(|p| p.process.pid == self.main)
            .expect("verified root")
            .process
    }
    pub fn exited(&self) -> Result<bool> {
        for process in &self.processes {
            if crate::process_generation_matches(
                process.process.pid,
                &process.process.creation_time_100ns.to_string(),
                None,
            )? {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests;
