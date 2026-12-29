//! Windows process ownership for the optional official DSH Web client.
use crate::{
    process_snapshot::{processes_with_parents, verified_command},
    verified_path::{
        FileIdentity, directory_identity, file_identity_from_handle, read_verified_file,
    },
    windows_local::{arguments, owned_ports},
};
use anyhow::{Context, Result, ensure};
use std::{
    collections::BTreeSet,
    fs::{File, OpenOptions},
    os::windows::{
        fs::OpenOptionsExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
        process::{ChildExt, CommandExt},
    },
    path::{Path, PathBuf},
    process::{Child, ChildStdout, Command, Stdio},
};
use windows_sys::Win32::{
    Storage::FileSystem::{FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ},
    System::{
        JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
            SetInformationJobObject,
        },
        Threading::{CREATE_NO_WINDOW, CREATE_SUSPENDED, ResumeThread},
    },
};

const ENTRY: &str = "node_modules/@deepseek-ai/dsh/lib/bin.js";
const INVALID: &str = "请选择 dsh.exe 或已安装的 @deepseek-ai/dsh/lib/bin.js";
const CHANGED: &str = "Harness 程序已变化，请重新确认";

fn search_path() -> impl Iterator<Item = PathBuf> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path)
        .filter(|dir| dir.is_absolute())
        .collect::<Vec<_>>()
        .into_iter()
}

pub(super) fn detect_cli() -> Option<PathBuf> {
    search_path()
        .flat_map(|dir| [dir.join("dsh.exe"), dir.join(ENTRY)])
        .filter_map(|path| path.canonicalize().ok())
        .find(|path| HarnessProgram::inspect(path).is_ok())
}

#[derive(PartialEq, Eq)]
struct Image {
    path: PathBuf,
    identity: FileIdentity,
}

impl Image {
    fn open(path: &Path) -> Result<(Self, File)> {
        directory_identity(path.parent().context(INVALID)?)?;
        let file = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)
            .context(INVALID)?;
        let metadata = file.metadata()?;
        let identity = file_identity_from_handle(&file, &metadata)?;
        ensure!(
            metadata.is_file()
                && !crate::verified_path::is_reparse(&metadata)
                && identity.links == 1,
            INVALID
        );
        Ok((
            Self {
                path: path.canonicalize()?,
                identity,
            },
            file,
        ))
    }

    fn pin(&self) -> Result<File> {
        let (current, file) = Self::open(&self.path)?;
        ensure!(current == *self, CHANGED);
        Ok(file)
    }
}

#[derive(PartialEq, Eq)]
pub struct HarnessProgram {
    host: Image,
    script: Option<Image>,
}

impl HarnessProgram {
    pub fn inspect(path: &Path) -> Result<Self> {
        ensure!(path.is_absolute(), INVALID);
        let (entry, _) = Image::open(path)?;
        if entry
            .path
            .file_name()
            .is_some_and(|name| name.eq_ignore_ascii_case("dsh.exe"))
        {
            return Ok(Self {
                host: entry,
                script: None,
            });
        }
        ensure!(entry.path.ends_with(ENTRY), INVALID);
        let package = entry.path.ancestors().nth(2).context(INVALID)?;
        let manifest =
            read_verified_file(&package.join("package.json"), None, 256 * 1024, "Harness")?
                .context(INVALID)?;
        let metadata: serde_json::Value = serde_json::from_slice(&manifest).context(INVALID)?;
        ensure!(
            metadata["name"] == "@deepseek-ai/dsh"
                && metadata["bin"]["dsh"] == "lib/bin.js"
                && metadata["version"] == super::CORE_VERSION,
            INVALID
        );
        let prefix = package.ancestors().nth(3).context(INVALID)?;
        let node = std::iter::once(prefix.to_path_buf())
            .chain(search_path())
            .find_map(|dir| dir.join("node.exe").canonicalize().ok())
            .context("请安装 Node.js，或选择独立的 dsh.exe")?;
        let (host, _) = Image::open(&node)?;
        Ok(Self {
            host,
            script: Some(entry),
        })
    }

    pub fn host(&self) -> &Path {
        &self.host.path
    }

    pub fn running(&self) -> Result<bool> {
        for (process, _) in processes_with_parents(self.host())? {
            let Some(script) = &self.script else {
                return Ok(true);
            };
            // Compare the entry path, not a bare node.exe process. Never make
            // an unrelated Node invocation's arguments part of a status reply.
            let args = arguments(verified_command(&process)?)?;
            for argument in args.iter().skip(1) {
                let path = Path::new(argument);
                if !path
                    .file_name()
                    .is_some_and(|name| name.eq_ignore_ascii_case("bin.js"))
                {
                    continue;
                }
                if !path.is_absolute() || path.canonicalize().ok().is_some_and(|p| p == script.path)
                {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    pub fn launch(
        &self,
        workspace: &Path,
        home: &Path,
    ) -> Result<(HarnessWebProcess, ChildStdout)> {
        let _host = self.host.pin()?;
        let _script = self.script.as_ref().map(Image::pin).transpose()?;
        let (mut probe, output) = self.spawn(workspace, home, &["--version"])?;
        super::verify_version(output, || Ok(probe.child.try_wait()?.is_some()))?;
        ensure!(probe.child.wait()?.success(), CHANGED);
        drop(probe);
        self.spawn(workspace, home, super::WEB_ARGS)
    }

    fn spawn(
        &self,
        workspace: &Path,
        home: &Path,
        args: &[&str],
    ) -> Result<(HarnessWebProcess, ChildStdout)> {
        let mut command = Command::new(self.host());
        if let Some(script) = &self.script {
            command.arg(&script.path);
        }
        command
            .args(args)
            .current_dir(workspace)
            .env("DSH_HOME", home)
            .env("NO_COLOR", "1")
            .env_remove("NODE_OPTIONS")
            .env_remove("NODE_PATH")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW | CREATE_SUSPENDED);
        let job = private_job()?;
        ensure!(!self.running()?, "请先退出已运行的 Harness");
        let mut child = command.spawn().context("无法启动 Harness")?;
        // SAFETY: the new primary thread is suspended. The handles belong to
        // these live objects, so the process cannot run outside the private job.
        let started = unsafe {
            AssignProcessToJobObject(job.as_raw_handle(), child.as_raw_handle()) != 0
                && ResumeThread(child.main_thread_handle().as_raw_handle()) == 1
        };
        if !started {
            let _ = child.kill();
            let _ = child.wait();
            anyhow::bail!("无法管理 Harness 子进程");
        }
        let stdout = child.stdout.take().context("无法读取 Harness 就绪状态")?;
        Ok((HarnessWebProcess { job, child }, stdout))
    }
}

fn private_job() -> Result<OwnedHandle> {
    // SAFETY: default non-inheritable handle, unnamed job and a fully
    // initialized JOB_OBJECT structure of the declared size.
    unsafe {
        let raw = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        ensure!(!raw.is_null(), "无法创建 Harness 进程组");
        let job = OwnedHandle::from_raw_handle(raw);
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        ensure!(
            SetInformationJobObject(
                raw,
                JobObjectExtendedLimitInformation,
                (&raw const limits).cast(),
                size_of_val(&limits) as u32
            ) != 0,
            "无法约束 Harness 进程组"
        );
        Ok(job)
    }
}

pub struct HarnessWebProcess {
    job: OwnedHandle,
    child: Child,
}

impl HarnessWebProcess {
    pub fn owns_listener(&mut self, port: u16) -> Result<bool> {
        Ok(self.child.try_wait()?.is_none()
            && owned_ports(self.child.id(), &BTreeSet::from([port]))? == [port]
            && self.child.try_wait()?.is_none())
    }

    pub fn stop(mut self) -> Result<()> {
        drop(self.job);
        self.child.wait().context("请核对 Harness 是否已经退出")?;
        Ok(())
    }
}
