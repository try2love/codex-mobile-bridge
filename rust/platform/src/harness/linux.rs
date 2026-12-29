//! A CLI worker may serve only its own DSH process. Verify the accepted socket,
//! not just a listener at the advertised port, before transmitting any data.
use crate::{
    LocalDirectoryIdentity, inspect_local_directory,
    secure_fs::effective_uid,
    terminal::{SessionLeader, executable},
};
use anyhow::{Context, Result, ensure};
use std::{
    collections::HashSet,
    env, fs,
    io::{BufRead, BufReader, Read},
    os::unix::{
        fs::{DirBuilderExt, FileTypeExt, MetadataExt},
        process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{ChildStdout, Command, Stdio},
};

const MISSING: &str = "请将 dsh 或官方 npm 入口加入 PATH 后再启动网关";
const CHANGED: &str = "Harness 程序或目录已变化，请重新确认";

#[derive(PartialEq, Eq)]
struct Image {
    path: PathBuf,
    device: u64,
    inode: u64,
    change: (i64, i64),
}

impl Image {
    fn find(name: &str) -> Result<Self> {
        let path = env::split_paths(&env::var_os("PATH").context(MISSING)?)
            .filter(|p| p.is_absolute())
            .map(|p| p.join(name))
            .find(|p| p.is_file() && executable(p))
            .context(MISSING)?
            .canonicalize()?;
        let meta = path.symlink_metadata()?;
        ensure!(
            meta.is_file()
                && meta.mode() & 0o022 == 0
                && [0, effective_uid()].contains(&meta.uid()),
            MISSING
        );
        ensure!(
            !path.to_str().context(MISSING)?.contains(char::is_control),
            MISSING
        );
        Ok(Self {
            path,
            device: meta.dev(),
            inode: meta.ino(),
            change: (meta.ctime(), meta.ctime_nsec()),
        })
    }
}

#[derive(PartialEq, Eq)]
pub struct HarnessProgram {
    program: Image,
    node: Option<Image>,
    workspace: LocalDirectoryIdentity,
    home: LocalDirectoryIdentity,
}

impl HarnessProgram {
    pub fn inspect(workspace: &Path, home: &Path) -> Result<Self> {
        let program = Image::find("dsh")?;
        let node = if program.path.ends_with("@deepseek-ai/dsh/lib/bin.js") {
            let package = program
                .path
                .parent()
                .and_then(Path::parent)
                .context(MISSING)?
                .join("package.json");
            ensure!(
                package.symlink_metadata()?.is_file() && package.metadata()?.len() <= 256 * 1024,
                MISSING
            );
            let manifest: serde_json::Value = serde_json::from_slice(&fs::read(package)?)?;
            ensure!(
                manifest["name"] == "@deepseek-ai/dsh"
                    && manifest["bin"]["dsh"] == "lib/bin.js"
                    && manifest["version"] == super::CORE_VERSION,
                MISSING
            );
            let node = Image::find("node")?;
            ensure!(
                node.path.file_name().is_some_and(|name| name == "node"),
                MISSING
            );
            Some(node)
        } else {
            ensure!(
                program.path.file_name().is_some_and(|name| name == "dsh"),
                MISSING
            );
            let mut magic = [0; 4];
            fs::File::open(&program.path)?.read_exact(&mut magic)?;
            ensure!(magic == *b"\x7fELF", MISSING);
            None
        };
        let workspace = inspect_local_directory(workspace)?;
        ensure!(
            !workspace.canonical_path.contains(char::is_control)
                && !home.to_str().context(CHANGED)?.contains(char::is_control),
            CHANGED
        );
        // This directory is fixed inside the current worker's private profile.
        // Never substitute a user's plugin home or desktop configuration.
        if !home.try_exists()? {
            fs::DirBuilder::new().mode(0o700).create(home)?;
        }
        let meta = home.symlink_metadata()?;
        ensure!(
            meta.uid() == effective_uid()
                && meta.mode() & 0o077 == 0
                && home.canonicalize()? == home,
            CHANGED
        );
        let identity = inspect_local_directory(home)?;
        ensure!(
            !Path::new(&workspace.canonical_path).starts_with(home.parent().context(CHANGED)?),
            CHANGED
        );
        for key in ["CMB_DSH_BINDING", "DSH_HOME"] {
            if let Some(value) = env::var_os(key) {
                let path = PathBuf::from(value);
                ensure!(
                    !path.starts_with(home)
                        && !path.canonicalize().is_ok_and(|p| p.starts_with(home)),
                    "Harness 官方 Web 需要独立的资料目录"
                );
            }
        }
        Ok(Self {
            program,
            node,
            workspace,
            home: identity,
        })
    }

    pub fn entry(&self) -> &Path {
        &self.program.path
    }
    pub fn host(&self) -> &Path {
        self.node.as_ref().map_or(self.entry(), |n| &n.path)
    }

    pub fn launch(&self) -> Result<(HarnessWebProcess, ChildStdout)> {
        let (probe, output) = self.spawn(&["--version"])?;
        super::verify_version(output, || probe.exited())?;
        ensure!(probe.0.finish()? == Some(0), CHANGED);
        self.spawn(super::WEB_ARGS)
    }

    fn spawn(&self, args: &[&str]) -> Result<(HarnessWebProcess, ChildStdout)> {
        let cwd = Path::new(&self.workspace.canonical_path);
        let home = Path::new(&self.home.canonical_path);
        ensure!(Self::inspect(cwd, home)? == *self, CHANGED);
        let mut command = Command::new(self.host());
        if self.node.is_some() {
            command.arg(self.entry());
        }
        command
            .args(args)
            .current_dir(cwd)
            .env("DSH_HOME", home)
            .env("NO_COLOR", "1")
            .env_remove("NODE_OPTIONS")
            .env_remove("NODE_PATH")
            .env_remove("_CMB_CLI_WORKER")
            .env_remove("CMB_DSH_BINDING")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        // SAFETY: only async-signal-safe session syscalls run between fork and exec.
        // The CLI worker itself ignores hangup when the terminal closes.
        unsafe {
            command.pre_exec(|| {
                if libc::setsid() < 0 || libc::signal(libc::SIGHUP, libc::SIG_DFL) == libc::SIG_ERR
                {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let mut child = command.spawn().context("无法启动 Harness")?;
        let output = child.stdout.take();
        let process = HarnessWebProcess(SessionLeader::from_leader(child));
        Ok((process, output.context(CHANGED)?))
    }
}

pub struct HarnessWebProcess(SessionLeader);

impl HarnessWebProcess {
    pub fn exited(&self) -> std::io::Result<bool> {
        self.0.exited()
    }

    pub fn owns_connection(&self, port: u16, client: u16) -> Result<bool> {
        ensure!(!self.exited()?);
        let mut sockets = HashSet::new();
        for file in fs::read_dir(format!("/proc/{}/fd", self.0.pid()))? {
            if let Ok(metadata) = fs::metadata(file?.path())
                && metadata.file_type().is_socket()
            {
                sockets.insert(metadata.ino());
            }
        }
        let local = format!("0100007F:{port:04X}");
        let peer = format!("0100007F:{client:04X}");
        let mut listener = false;
        let mut accepted = false;
        for line in BufReader::new(fs::File::open("/proc/self/net/tcp")?)
            .lines()
            .skip(1)
        {
            let line = line?;
            let mut fields = line.split_ascii_whitespace().skip(1);
            if fields.next() != Some(&local) {
                continue;
            }
            let remote = fields.next();
            let state = fields.next();
            let inode = fields.nth(5).context(CHANGED)?.parse::<u64>()?;
            match state {
                Some("0A") => {
                    ensure!(sockets.contains(&inode));
                    listener = true;
                }
                Some("01") if remote == Some(&peer) => accepted = sockets.contains(&inode),
                _ => {}
            }
        }
        Ok(listener && accepted && !self.exited()?)
    }
}
