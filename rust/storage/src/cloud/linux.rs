use super::service;
use anyhow::{Context, Result, ensure};
use std::{
    io::{Read, Write},
    path::Path,
    process::{Command, Stdio},
};
use zeroize::Zeroizing;

fn command(root: &Path, id: &str, operation: &str) -> Result<Command> {
    let mut cmd = Command::new("/usr/bin/timeout");
    cmd.args(["--kill-after=1", "10", "/usr/bin/secret-tool", operation])
        .env("SECRET_BACKEND", "service")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if operation == "store" {
        cmd.arg("--label=Codex Mobile Bridge (Cloud)");
    }
    // Match all attributes of the existing Secret Service item on replacement.
    cmd.args([
        "username",
        id,
        "service",
        &service(root)?,
        "application",
        "Python keyring library",
    ]);
    Ok(cmd)
}

pub(super) fn read(root: &Path, id: &str) -> Result<Zeroizing<String>> {
    let mut child = command(root, id, "lookup")?
        .stdout(Stdio::piped())
        .spawn()?;
    let mut text = Zeroizing::new(String::new());
    let result = child
        .stdout
        .take()
        .context("无法读取密钥环输出")?
        .take(65537)
        .read_to_string(&mut text);
    let status = child.wait()?;
    ensure!(
        status.success() && (1..=65536).contains(&result?),
        "未找到此云账号的系统凭据"
    );
    Ok(text)
}

pub(super) fn replace(root: &Path, id: &str, previous: &str, next: &str) -> Result<()> {
    ensure!(read(root, id)?.as_str() == previous, "云账号凭据已变化");
    let mut child = command(root, id, "store")?.stdin(Stdio::piped()).spawn()?;
    let write = child
        .stdin
        .take()
        .context("无法连接密钥环输入")?
        .write_all(next.as_bytes());
    let status = child.wait()?;
    write?;
    ensure!(
        status.success() && read(root, id)?.as_str() == next,
        "云账号登录续期未确认"
    );
    Ok(())
}
