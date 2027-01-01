//! The isolated native plugin invokes this same CLI. It can submit only a
//! lifecycle event to the already-running instance in its original profile.
use crate::control::{self, access};
use anyhow::{Context, Result, ensure};
use bridge_gateway::{HookEvent, HookKind};
use bridge_storage::{Directory, replace};
use rustix::fs::{FlockOperation, OFlags, flock};
use serde_json::{Value, json};
use std::{
    env,
    ffi::OsString,
    fs::{self, File},
    io::{ErrorKind, Read},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    time::Duration,
};

const PLUGIN: &str = "codex-mobile-bridge";
const LIMIT: u64 = 4 * 1024 * 1024;

fn checked_directory(path: &Path) -> Result<()> {
    let metadata = fs::symlink_metadata(path)?;
    ensure!(
        metadata.is_dir()
            && metadata.uid() == rustix::process::geteuid().as_raw()
            && metadata.mode() & 0o022 == 0,
        "插件目录不属于当前用户或可由他人修改"
    );
    Ok(())
}

fn plugin_dir(home: &Path, create: bool) -> Result<Option<PathBuf>> {
    ensure!(home.is_absolute() && home.canonicalize()? == home);
    checked_directory(home)?;
    let mut path = home.to_path_buf();
    for part in [".gemini", "config", "plugins", PLUGIN] {
        path.push(part);
        if create {
            match fs::DirBuilder::new().mode(0o700).create(&path) {
                Ok(()) => {}
                Err(err) if err.kind() == ErrorKind::AlreadyExists => {}
                Err(err) => return Err(err.into()),
            }
        } else if fs::symlink_metadata(&path).is_err_and(|err| err.kind() == ErrorKind::NotFound) {
            return Ok(None);
        }
        checked_directory(&path)?;
    }
    Ok(Some(path))
}

fn read(path: &Path) -> Result<Option<Value>> {
    let file = match File::options()
        .read(true)
        .custom_flags((OFlags::NOFOLLOW | OFlags::NONBLOCK).bits() as i32)
        .open(path)
    {
        Ok(file) => file,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(err.into()),
    };
    let metadata = file.metadata()?;
    ensure!(
        metadata.is_file()
            && metadata.nlink() == 1
            && metadata.len() < 65536
            && metadata.uid() == rustix::process::geteuid().as_raw()
            && metadata.mode() & 0o077 == 0
    );
    let mut bytes = Vec::new();
    file.take(65536).read_to_end(&mut bytes)?;
    ensure!(bytes.len() < 65536);
    Ok(Some(serde_json::from_slice(&bytes)?))
}

fn quote(path: &Path) -> Result<String> {
    let text = path.to_str().context("插件路径必须使用 UTF-8")?;
    ensure!(!text.chars().any(char::is_control));
    Ok(format!("'{}'", text.replace('\'', "'\\''")))
}

fn manifest() -> Value {
    json!({"name":PLUGIN,"displayName":"Codex Mobile Bridge","version":"1.0.0",
        "description":"Antigravity lifecycle hooks for the local Bridge Linux CLI."})
}

fn hooks(directory: &Directory, enabled: bool) -> Result<Value> {
    let executable = quote(&env::current_exe()?)?;
    let profile = quote(directory.root())?;
    let command = |event: &str| {
        json!({"type":"command","timeout":if event == "pre_tool_use" {290} else {5},
        "command":format!("{executable} antigravity-hook {event} --state-dir {profile}")})
    };
    Ok(json!({(PLUGIN): {
        "enabled":enabled,
        "SessionStart":[command("session_start")],
        "PreInvocation":[command("pre_invocation")],
        "PostInvocation":[command("post_invocation")],
        "PreToolUse":[{"matcher":"run_command|send_command_input|edit_file|write_file|replace_file_content|multi_replace_file_content|write_to_file|call_mcp_tool|browser_.*|computer_act|script_run","hooks":[command("pre_tool_use")]}],
        "PostToolUse":[{"matcher":"*","hooks":[command("post_tool_use")]}],
        "Stop":[command("stop")],
    }}))
}

// A different executable, old plugin, or second profile cannot take ownership
// by merely registering the same plugin name.
fn inspect(directory: &Directory, plugin: &Path) -> Result<bool> {
    let owner = read(&plugin.join("plugin.json"))?;
    let current = read(&plugin.join("hooks.json"))?;
    if owner.is_none() && current.is_none() {
        ensure!(fs::read_dir(plugin)?.next().is_none());
        return Ok(false);
    }
    ensure!(owner == Some(manifest()), "已有其他插件使用此目录");
    let Some(current) = current else {
        return Ok(false);
    };
    let enabled = current[PLUGIN]["enabled"]
        .as_bool()
        .context("插件开关无效")?;
    ensure!(
        current == hooks(directory, enabled)?,
        "插件属于另一程序或资料目录"
    );
    Ok(enabled)
}

pub fn installed(directory: &Directory) -> Result<bool> {
    let home = env::home_dir().context("缺少用户目录")?;
    let Some(plugin) = plugin_dir(&home, false)? else {
        return Ok(false);
    };
    inspect(directory, &plugin)
}

pub fn set_enabled(directory: &Directory, enabled: bool) -> Result<()> {
    let home = env::home_dir().context("缺少用户目录")?;
    configure(&home, directory, enabled)
}

fn configure(home: &Path, directory: &Directory, enabled: bool) -> Result<()> {
    let Some(plugin) = plugin_dir(home, enabled)? else {
        return Ok(());
    };
    let lock = File::options()
        .read(true)
        .custom_flags((OFlags::DIRECTORY | OFlags::NOFOLLOW).bits() as i32)
        .open(&plugin)?;
    flock(&lock, FlockOperation::NonBlockingLockExclusive)?;
    if inspect(directory, &plugin)? == enabled {
        return Ok(());
    }
    let config = serde_json::to_vec_pretty(&hooks(directory, enabled)?)?;
    let owner = plugin.join("plugin.json");
    if !owner.try_exists()? {
        replace(&owner, &serde_json::to_vec_pretty(&manifest())?)?;
    }
    replace(&plugin.join("hooks.json"), &config)?;
    ensure!(inspect(directory, &plugin)? == enabled);
    Ok(())
}

pub fn run(mut args: impl Iterator<Item = OsString>) -> Result<()> {
    let raw = args.next().unwrap_or_default();
    let fallback = if raw == "pre_tool_use" {
        json!({"decision":"ask"})
    } else {
        json!({})
    };
    let mut send = || -> Result<Value> {
        let kind: HookKind = serde_json::from_value(json!(raw.to_str().context("无效事件")?))?;
        ensure!(args.next().as_deref() == Some(std::ffi::OsStr::new("--state-dir")));
        let path = PathBuf::from(args.next().context("缺少资料目录")?);
        ensure!(args.next().is_none() && path.is_absolute() && path.canonicalize()? == path);
        checked_directory(&path)?;
        ensure!(path.join(".rust-gateway-v1").symlink_metadata()?.is_file());
        let directory = Directory::open(path)?;
        ensure!(installed(&directory)?);
        let mut input = Vec::new();
        std::io::stdin()
            .lock()
            .take(LIMIT + 1)
            .read_to_end(&mut input)?;
        let event = HookEvent::parse(kind, &input)?;
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()?;
        runtime.block_on(async {
            let worker = control::status(&directory).await?.context("网关未运行")?;
            let send = |op| {
                tokio::time::timeout(
                    Duration::from_secs(4),
                    access::send(&directory, worker.instance_id, op),
                )
            };
            let mut reply = send(access::Operation::Hook(event)).await??;
            if kind == HookKind::PreToolUse
                && let Some(ticket) = reply.get("wait")
            {
                let id = serde_json::from_value(ticket.clone())?;
                let start = std::time::Instant::now();
                loop {
                    ensure!(start.elapsed() < Duration::from_secs(280));
                    tokio::time::sleep(Duration::from_millis(400)).await;
                    reply = send(access::Operation::HookResult(id)).await??;
                    if reply.get("wait").is_none() {
                        break;
                    }
                }
            }
            Ok(reply)
        })
    };
    println!("{}", send().unwrap_or(fallback));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn antigravity_plugin_is_private_bound_to_one_profile_and_rejects_foreign_files() -> Result<()>
    {
        let home = tempfile::tempdir()?;
        let directory = Directory::open(home.path().join("my 'profile"))?;
        let other = Directory::open(home.path().join("other"))?;
        assert!(plugin_dir(home.path(), false)?.is_none());
        configure(home.path(), &directory, true)?;
        let plugin = plugin_dir(home.path(), false)?.unwrap();
        assert!(inspect(&directory, &plugin)?);
        assert!(configure(home.path(), &other, true).is_err());
        let command =
            hooks(&directory, true)?[PLUGIN]["PreToolUse"][0]["hooks"][0]["command"].clone();
        assert!(command.as_str().unwrap().contains("'\\''profile'"));
        configure(home.path(), &directory, false)?;
        assert!(!inspect(&directory, &plugin)?);
        let outside = home.path().join("other-file");
        fs::write(&outside, b"keep")?;
        fs::remove_file(plugin.join("hooks.json"))?;
        symlink(&outside, plugin.join("hooks.json"))?;
        assert!(configure(home.path(), &directory, true).is_err());
        assert_eq!(fs::read(outside)?, b"keep");
        Ok(())
    }
}
