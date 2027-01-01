mod http_fixtures;
mod runners;
#[cfg(test)]
mod tests;

use anyhow::{Context, Result, bail};
use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::thread;
use std::time::{Duration, Instant};

pub fn main(name: &str) -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    match dispatch(name, &args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("test-ios-{name}: {error:#}");
            ExitCode::from(1)
        }
    }
}

pub fn dispatch(name: &str, args: &[String]) -> Result<()> {
    let root = repo_root();
    match name {
        "binding-recovery" => runners::run_binding_recovery(&root, args),
        "channel-binding" => runners::run_channel_binding(&root, args),
        "cloud-home" => runners::run_cloud_home(&root, args),
        "cloud-network" => runners::run_cloud_network(&root, args),
        "cloud" => runners::run_cloud(&root, args),
        "display-storage" => runners::run_display_storage(&root, args),
        "downloads" => runners::run_downloads(&root, args),
        "events" => runners::run_events(&root, args),
        "mermaid-navigation" => runners::run_mermaid_navigation(&root, args),
        "native-navigation" => runners::run_native_navigation(&root, args),
        "notification-routing" => runners::run_notification_routing(&root, args),
        "notification-source" => runners::run_notification_source(&root, args),
        "notification-sources" => runners::run_notification_sources(&root, args),
        "reachability" => runners::run_reachability(&root, args),
        other => bail!("unknown iOS test runner {other}"),
    }
}

pub fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("rust/tools manifest lives two levels under repo root")
        .to_path_buf()
}

pub fn work_dir(root: &Path, default_relative: &str, allow_env: bool) -> Result<PathBuf> {
    let dir = if allow_env {
        match env::var_os("BRIDGE_MOBILE_TEST_WORK") {
            Some(value) if !value.is_empty() => PathBuf::from(value),
            _ => root.join(default_relative),
        }
    } else {
        root.join(default_relative)
    };
    fs::create_dir_all(&dir).with_context(|| format!("create {}", dir.display()))?;
    Ok(dir)
}

pub fn no_extra_args(name: &str, args: &[String]) -> Result<()> {
    if !args.is_empty() {
        bail!(
            "test-ios-{name} does not accept arguments: {}",
            args.join(" ")
        );
    }
    Ok(())
}

pub fn read_text(path: &Path) -> Result<String> {
    let raw = fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?;
    Ok(normalize_newlines(&raw))
}

pub fn normalize_newlines(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

pub fn write_text(path: &Path, content: &str) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).with_context(|| format!("create {}", parent.display()))?;
    }
    fs::write(path, content.as_bytes()).with_context(|| format!("write {}", path.display()))
}

pub fn slice_between<'a>(source: &'a str, start: &str, end: &str) -> Result<&'a str> {
    let offset = source
        .find(start)
        .with_context(|| format!("missing Swift start marker {start:?}"))?;
    let limit = source[offset..]
        .find(end)
        .map(|delta| offset + delta)
        .with_context(|| format!("missing Swift end marker {end:?} after {start:?}"))?;
    Ok(&source[offset..limit])
}

pub fn slice_between_first<'a>(source: &'a str, start: &str, end: &str) -> Result<&'a str> {
    let offset = source
        .find(start)
        .with_context(|| format!("missing Swift start marker {start:?}"))?;
    let limit = source
        .find(end)
        .with_context(|| format!("missing Swift end marker {end:?}"))?;
    if limit < offset {
        bail!("Swift end marker {end:?} precedes start marker {start:?}");
    }
    Ok(&source[offset..limit])
}

pub fn replace_first(text: &str, from: &str, to: &str) -> String {
    if let Some(index) = text.find(from) {
        let mut out = String::with_capacity(text.len() - from.len() + to.len());
        out.push_str(&text[..index]);
        out.push_str(to);
        out.push_str(&text[index + from.len()..]);
        out
    } else {
        text.to_string()
    }
}

pub fn xml_escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

pub fn plist_xml(entries: &[(&str, PlistValue<'_>)]) -> String {
    let mut xml = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
<plist version=\"1.0\">\n\
<dict>\n",
    );
    for (key, value) in entries {
        xml.push_str(&format!("\t<key>{}</key>\n", xml_escape(key)));
        value.write(&mut xml, 1);
    }
    xml.push_str("</dict>\n</plist>\n");
    xml
}

pub enum PlistValue<'a> {
    Str(&'a str),
    Bool(bool),
    Ints(&'a [i64]),
    Strs(&'a [&'a str]),
}

impl PlistValue<'_> {
    fn write(&self, out: &mut String, indent: usize) {
        let tabs = "\t".repeat(indent);
        match self {
            PlistValue::Str(value) => {
                out.push_str(&format!("{tabs}<string>{}</string>\n", xml_escape(value)));
            }
            PlistValue::Bool(true) => out.push_str(&format!("{tabs}<true/>\n")),
            PlistValue::Bool(false) => out.push_str(&format!("{tabs}<false/>\n")),
            PlistValue::Ints(values) => {
                out.push_str(&format!("{tabs}<array>\n"));
                for value in *values {
                    out.push_str(&format!("{tabs}\t<integer>{value}</integer>\n"));
                }
                out.push_str(&format!("{tabs}</array>\n"));
            }
            PlistValue::Strs(values) => {
                out.push_str(&format!("{tabs}<array>\n"));
                for value in *values {
                    out.push_str(&format!("{tabs}\t<string>{}</string>\n", xml_escape(value)));
                }
                out.push_str(&format!("{tabs}</array>\n"));
            }
        }
    }
}

pub fn run_command(
    program: &str,
    args: &[String],
    cwd: Option<&Path>,
    extra_env: Option<&BTreeMap<String, String>>,
    timeout: Option<Duration>,
) -> Result<()> {
    let mut command = Command::new(program);
    command.args(args);
    if let Some(dir) = cwd {
        command.current_dir(dir);
    }
    if let Some(vars) = extra_env {
        command.envs(vars);
    }
    let label = format!("{program} {}", args.join(" "));
    let mut child = command
        .spawn()
        .with_context(|| format!("failed to spawn {label}"))?;
    let started = Instant::now();
    let status = loop {
        if let Some(status) = child
            .try_wait()
            .with_context(|| format!("failed while waiting for {label}"))?
        {
            break status;
        }
        if let Some(limit) = timeout
            && started.elapsed() >= limit
        {
            let _ = child.kill();
            let _ = child.wait();
            bail!("{label} timed out after {}s", limit.as_secs_f32());
        }
        thread::sleep(Duration::from_millis(10));
    };
    if !status.success() {
        bail!("{label} exited with {status}");
    }
    Ok(())
}

pub fn capture_stdout(program: &str, args: &[String], cwd: Option<&Path>) -> Result<String> {
    let mut command = Command::new(program);
    command
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit());
    if let Some(dir) = cwd {
        command.current_dir(dir);
    }
    let label = format!("{program} {}", args.join(" "));
    let mut child = command
        .spawn()
        .with_context(|| format!("failed to spawn {label}"))?;
    let mut stdout = Vec::new();
    if let Some(mut pipe) = child.stdout.take() {
        pipe.read_to_end(&mut stdout)
            .with_context(|| format!("read stdout from {label}"))?;
    }
    let status = child
        .wait()
        .with_context(|| format!("failed while waiting for {label}"))?;
    if !status.success() {
        bail!("{label} exited with {status}");
    }
    String::from_utf8(stdout).with_context(|| format!("{label} produced non-UTF-8 output"))
}

pub fn path_arg(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}
