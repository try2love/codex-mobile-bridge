//! The same foreground-only Windows helper used by the original setup dialog.
//! Input comes exclusively from the compiled connector and this operation's key.
use super::super::client_accounts::native::pin_directory;
use super::{CHANGED, Target, plain_path};
use anyhow::{Context, Result, bail, ensure};
use bridge_platform::verified_path::{directory_identity, is_reparse};
use bridge_providers::claude_desktop::REVISION;
use serde_json::json;
use std::{
    fs::File,
    io::{Read, Write},
    os::windows::{fs::OpenOptionsExt, process::CommandExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};
use windows_sys::Win32::Storage::FileSystem::{FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ};
use zeroize::Zeroizing;

const SOURCE: &str = include_str!("../../../../../bridge/clients/claude/connector.js");
const HELPER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/claude-bridge-helper.exe"));
const INVALID: &str = "Claude 连接器与原生助手的输入格式不一致";

pub(super) fn script(workspace: &Path, token: &str, generation: &str) -> Result<Zeroizing<String>> {
    let config = json!({"transport":"file","cwd":workspace,"token":token,"generation":generation,
        "reconnect":false,"connectorRevision":REVISION,"request":"request.json","response":"response.json"});
    let encoded = serde_json::to_string(&config)?;
    let mut rendered = String::from("/* codex bridge connector */");
    let mut comment = false;
    for line in SOURCE.lines().map(str::trim) {
        if line.starts_with("/*") {
            comment = true;
        }
        if comment {
            comment = !line.contains("*/");
            continue;
        }
        if line.is_empty() || line.starts_with("//") {
            continue;
        }
        ensure!(!line.contains(char::from(96)), INVALID);
        rendered.push(' ');
        rendered.push_str(&line.replace("__BRIDGE_CONFIG__", &encoded));
        // The native accessibility control exposes at most 3500 UTF-16 units
        // per line. Split only at a source boundary, never inside configuration.
        if line.ends_with([';', '{']) {
            rendered.push('\r');
        }
    }
    let mut result = Zeroizing::new(String::new());
    let mut current = 0;
    for part in rendered.split('\r').filter(|s| !s.is_empty()) {
        let length = part.encode_utf16().count();
        ensure!(length <= 3500, INVALID);
        if current + length > 3500 {
            result.push('\n');
            result.push_str(part.trim_start());
            current = part.trim_start().encode_utf16().count();
        } else {
            result.push_str(part);
            current += length;
        }
    }
    ensure!(result.lines().count() <= 16, INVALID);
    Ok(result)
}

fn locked(path: &Path, bytes: &[u8]) -> Result<File> {
    File::create_new(path)?.write_all(bytes)?;
    let file = File::options()
        .read(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .share_mode(FILE_SHARE_READ)
        .open(path)?;
    let meta = file.metadata()?;
    ensure!(
        meta.is_file() && !is_reparse(&meta) && meta.len() == bytes.len() as u64,
        CHANGED
    );
    let mut actual = Zeroizing::new(Vec::new());
    (&file).read_to_end(&mut actual)?;
    ensure!(*actual == bytes, CHANGED);
    Ok(file)
}

pub(super) struct Helper {
    exe: PathBuf,
    _image: File,
    _pin: File,
    _scratch: tempfile::TempDir,
}

impl Helper {
    pub fn new(root: &Path) -> Result<Self> {
        let scratch = tempfile::Builder::new()
            .prefix("claude-setup-")
            .tempdir_in(root)?;
        let pin = pin_directory(&directory_identity(scratch.path())?)?;
        let exe = plain_path(scratch.path())?.join("claude-bridge-helper.exe");
        let image = locked(&exe, HELPER)?;
        Ok(Self {
            exe,
            _image: image,
            _pin: pin,
            _scratch: scratch,
        })
    }

    pub fn submit(&self, target: &Target, source: &str, cancel: &AtomicBool) -> Result<()> {
        let script = self.exe.with_file_name("console-connect.js");
        let input = locked(&script, source.as_bytes())?;
        let result = self.run(target, &script, cancel, Duration::from_secs(25));
        drop(input);
        std::fs::remove_file(&script)?;
        result
    }

    pub fn cleanup(&self, target: &Target, cancel: &AtomicBool) -> Result<()> {
        self.run(
            target,
            Path::new("--close-devtools"),
            cancel,
            Duration::from_secs(6),
        )
    }

    fn run(
        &self,
        target: &Target,
        argument: &Path,
        cancel: &AtomicBool,
        duration: Duration,
    ) -> Result<()> {
        target.verify()?;
        ensure!(!cancel.load(Ordering::Acquire), "已取消连接");
        let process = &target.process;
        let mut child = Command::new(&self.exe)
            .arg(process.pid.to_string())
            .arg(argument)
            .arg(plain_path(&process.image_path)?)
            .env(
                "CMB_CLAUDE_MAIN_FILETIME",
                process.creation_time_100ns.to_string(),
            )
            .current_dir(self.exe.parent().context(CHANGED)?)
            .creation_flags(0x08000000)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .context("无法启动 Claude 原生助手")?;
        let deadline = Instant::now() + duration;
        loop {
            match child.try_wait() {
                Ok(Some(status)) => {
                    ensure!(
                        status.success(),
                        "Claude 自动连接未完成，请检查开发者模式、桌面焦点和窗口"
                    );
                    return target.verify();
                }
                Ok(None) if Instant::now() < deadline && !cancel.load(Ordering::Acquire) => {
                    std::thread::sleep(Duration::from_millis(75))
                }
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    bail!("Claude 连接已取消或超时，请核对原应用")
                }
            }
        }
    }
}
