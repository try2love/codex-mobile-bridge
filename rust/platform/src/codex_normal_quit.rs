//! Account writes respect the current shared normal-quit receipt, including all
//! renderers and writers. A missing GUI process alone does not settle a quit.
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, de};
use std::{collections::BTreeMap, fmt, io};

pub const CODEX_DESKTOP_QUIT_PENDING: &str =
    "上次 Codex 正常退出结果尚未确认，请先在电脑端核对原进程完整退出";
const LIMIT: u64 = 65536;

#[derive(Deserialize, PartialEq, Eq)]
struct Process {
    pid: u32,
    created: u64,
    session: u32,
    image: String,
}

struct Processes(BTreeMap<u32, Process>);

impl<'de> Deserialize<'de> for Processes {
    fn deserialize<D: de::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct UniqueProcesses;
        impl<'de> de::Visitor<'de> for UniqueProcesses {
            type Value = Processes;
            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a unique process identity map")
            }
            fn visit_map<M: de::MapAccess<'de>>(self, mut map: M) -> Result<Self::Value, M::Error> {
                let mut processes = BTreeMap::new();
                while let Some((key, process)) = map.next_entry::<String, Process>()? {
                    let pid: u32 = key.parse().map_err(de::Error::custom)?;
                    if pid == 0 || key != pid.to_string() || process.pid != pid {
                        return Err(de::Error::custom("invalid process identity key"));
                    }
                    if processes.insert(pid, process).is_some() {
                        return Err(de::Error::custom("duplicate process identity"));
                    }
                }
                Ok(Processes(processes))
            }
        }
        deserializer.deserialize_map(UniqueProcesses)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Target {
    executable: String,
    home: String,
    app: Process,
    processes: Processes,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Receipt {
    version: u8,
    phase: String,
    target: Target,
}

impl Receipt {
    fn parse(bytes: &[u8]) -> Result<Self> {
        ensure!(bytes.len() as u64 <= LIMIT, CODEX_DESKTOP_QUIT_PENDING);
        let value: Self = serde_json::from_slice(bytes).context(CODEX_DESKTOP_QUIT_PENDING)?;
        ensure!(
            value.version == 1
                && value.phase == "submitted"
                && !value.target.executable.is_empty()
                && !value.target.home.is_empty()
                && !value.target.processes.0.is_empty()
                && value.target.processes.0.get(&value.target.app.pid) == Some(&value.target.app),
            CODEX_DESKTOP_QUIT_PENDING
        );
        for process in value.target.processes.0.values() {
            ensure!(
                process.created > 0 && process.session > 0 && !process.image.is_empty(),
                CODEX_DESKTOP_QUIT_PENDING
            );
        }
        Ok(value)
    }

    fn check(&self, mut alive: impl FnMut(u32, &str) -> io::Result<bool>) -> Result<()> {
        for process in self.target.processes.0.values() {
            ensure!(
                !alive(process.pid, &process.created.to_string())
                    .context(CODEX_DESKTOP_QUIT_PENDING)?,
                CODEX_DESKTOP_QUIT_PENDING
            );
        }
        Ok(())
    }
}

#[cfg(windows)]
mod native {
    use super::*;
    use crate::{
        codex_private::{PrivateUser, lock, pin},
        verified_path::{directory_metadata, file_identity_from_handle, is_reparse},
    };
    use std::{
        fs::File,
        io::Read,
        os::windows::fs::OpenOptionsExt,
        path::{Path, PathBuf},
    };
    use windows_sys::Win32::Storage::FileSystem::{FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ};

    fn read(path: &Path, user: &PrivateUser) -> Result<Option<Vec<u8>>> {
        let file = match File::options()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)
        {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        let metadata = file.metadata()?;
        ensure!(
            metadata.is_file()
                && !is_reparse(&metadata)
                && metadata.len() <= LIMIT
                && file_identity_from_handle(&file, &metadata)?.links == 1,
            CODEX_DESKTOP_QUIT_PENDING
        );
        user.verify_private(&file)?;
        let mut bytes = Vec::new();
        file.take(LIMIT + 1).read_to_end(&mut bytes)?;
        Ok(Some(bytes))
    }

    fn check(path: &Path, user: &PrivateUser) -> Result<()> {
        if let Some(bytes) = read(path, user)? {
            Receipt::parse(&bytes)?
                .check(|pid, created| crate::process_generation_matches(pid, created, None))?;
        }
        Ok(())
    }

    /// A passive list can report a blocker without creating lifecycle state.
    pub fn check_codex_desktop_quit(home: &Path) -> Result<()> {
        let read = || {
            let _home = pin(home)?;
            let root = home.join("bridge-desktop-runtime");
            if directory_metadata(&root)?.is_none() {
                return Ok(());
            }
            let user = PrivateUser::current()?;
            let root_pin = pin(&root)?;
            user.verify_private(&root_pin)?;
            let records = root.join("records");
            if directory_metadata(&records)?.is_none() {
                return Ok(());
            }
            let records_pin = pin(&records)?;
            user.verify_private(&records_pin)?;
            check(&records.join("normal-quit.json"), &user)
        };
        read().map_err(|_: anyhow::Error| anyhow::anyhow!(CODEX_DESKTOP_QUIT_PENDING))
    }

    /// Held across authentication RPCs, drains, file writes and reconciliation.
    /// The first byte matches the existing shared initialize.lock on Windows.
    pub struct CodexDesktopLifecycle {
        user: PrivateUser,
        receipt: PathBuf,
        _lock: File,
        _directories: [File; 3],
    }

    impl CodexDesktopLifecycle {
        pub fn acquire(home: &Path) -> Result<Self> {
            let acquire = || {
                let user = PrivateUser::current()?;
                let home_pin = pin(home)?;
                let root = home.join("bridge-desktop-runtime");
                let root_pin = user.create_private(&root, true)?;
                let records = root.join("records");
                let records_pin = user.create_private(&records, true)?;
                let lock = lock(&records.join("initialize.lock"), true)?;
                let guard = Self {
                    user,
                    receipt: records.join("normal-quit.json"),
                    _lock: lock,
                    _directories: [home_pin, root_pin, records_pin],
                };
                guard.check()?;
                Ok(guard)
            };
            acquire().map_err(|_: anyhow::Error| anyhow::anyhow!(CODEX_DESKTOP_QUIT_PENDING))
        }

        pub fn check(&self) -> Result<()> {
            check(&self.receipt, &self.user)
                .map_err(|_| anyhow::anyhow!(CODEX_DESKTOP_QUIT_PENDING))
        }

        /// This guard holds the shared initialization lock until dispatch has
        /// settled. Keep every original writer generation in the shared record.
        pub fn submit_quit(&self, target: &crate::CodexDesktopQuitTarget) -> Result<Vec<u8>> {
            use serde_json::{Map, Value, json};
            use std::io::Write;
            self.check()?;
            ensure!(
                crate::verified_path::directory_identity(&crate::opened_file_path(
                    &self._directories[0]
                )?)? == target.home,
                CODEX_DESKTOP_QUIT_PENDING
            );
            ensure!(
                crate::verified_path::directory_identity(Path::new(&target.home.canonical_path))?
                    == target.home,
                CODEX_DESKTOP_QUIT_PENDING
            );
            let identity = |process: &crate::ProcessSnapshot| -> Result<Value> {
                let mut session = 0;
                ensure!(
                    unsafe {
                        windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId(
                            process.pid,
                            &mut session,
                        )
                    } != 0
                        && session > 0,
                    CODEX_DESKTOP_QUIT_PENDING
                );
                ensure!(
                    crate::process_snapshot::process_snapshot_for_pid(process.pid)?.as_ref()
                        == Some(process),
                    CODEX_DESKTOP_QUIT_PENDING
                );
                Ok(
                    json!({"pid":process.pid,"created":process.creation_time_100ns,"session":session,"image":process.image_path}),
                )
            };
            let mut processes = Map::new();
            for member in &target.processes {
                processes.insert(member.process.pid.to_string(), identity(&member.process)?);
            }
            let bytes = serde_json::to_vec(&json!({"version":1,"phase":"submitted","target":{
                "executable":target.application,"home":target.home.canonical_path,
                "app":identity(target.main_process())?,"processes":processes
            }}))?;
            Receipt::parse(&bytes)?;
            let temporary = self
                .receipt
                .with_file_name(format!("pending-quit-{}.json", uuid::Uuid::new_v4()));
            let result = (|| {
                let mut file = self.user.create_private(&temporary, false)?;
                file.write_all(&bytes)?;
                file.sync_all()?;
                drop(file);
                self.check()?;
                if read(&self.receipt, &self.user)?.is_some() {
                    std::fs::remove_file(&self.receipt)?;
                }
                std::fs::rename(&temporary, &self.receipt)?;
                ensure!(
                    read(&self.receipt, &self.user)?.as_deref() == Some(bytes.as_slice()),
                    CODEX_DESKTOP_QUIT_PENDING
                );
                Ok(bytes)
            })();
            if temporary.try_exists()? {
                let _ = std::fs::remove_file(&temporary);
            }
            result
        }

        /// Only a definitive pre-dispatch failure can revoke this exact record.
        pub fn withdraw_unsubmitted_quit(&self, expected: &[u8]) -> Result<()> {
            ensure!(
                read(&self.receipt, &self.user)?.as_deref() == Some(expected),
                CODEX_DESKTOP_QUIT_PENDING
            );
            std::fs::remove_file(&self.receipt)?;
            Ok(())
        }
    }

    #[cfg(test)]
    mod tests;
}

#[cfg(windows)]
pub use native::{CodexDesktopLifecycle, check_codex_desktop_quit};

#[cfg(test)]
mod tests;
