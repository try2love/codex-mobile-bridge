use std::path::{Path, PathBuf};

#[cfg(any(target_os = "linux", windows))]
const CORE_VERSION: &str = "0.4.0-rc.1";

#[cfg(any(target_os = "linux", windows))]
const WEB_ARGS: &[&str] = &[
    "--profile",
    "web",
    "--no-open",
    "--host",
    "127.0.0.1",
    "--port",
    "0",
];

#[cfg(any(target_os = "linux", windows))]
fn verify_version(
    output: std::process::ChildStdout,
    mut exited: impl FnMut() -> std::io::Result<bool>,
) -> anyhow::Result<()> {
    use std::{
        io::Read,
        time::{Duration, Instant},
    };
    const INVALID: &str = "请升级到当前支持的 DeepSeek Harness 核心";
    let deadline = Instant::now() + Duration::from_secs(8);
    // Only the user's explicit launch runs this probe. The caller retains
    // its process group or Job until the probe has finished or timed out.
    let (send, receive) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("harness-version".into())
        .spawn(move || {
            let mut line = String::new();
            let valid = output.take(128).read_to_string(&mut line).is_ok()
                && line.trim_end_matches(['\r', '\n']) == CORE_VERSION;
            let _ = send.send(valid);
        })?;
    anyhow::ensure!(
        matches!(
            receive.recv_timeout(deadline.saturating_duration_since(Instant::now())),
            Ok(true)
        ),
        INVALID
    );
    while !exited()? {
        anyhow::ensure!(Instant::now() < deadline, INVALID);
        std::thread::sleep(Duration::from_millis(20));
    }
    Ok(())
}

#[cfg(target_os = "linux")]
pub(crate) mod linux;
#[cfg(windows)]
pub(crate) mod web;

#[cfg(target_os = "windows")]
const HARNESS_EXECUTABLE_NAMES: &[&str] = &[
    "DeepSeek Harness.exe",
    "DeepSeekHarness.exe",
    "DSH Desktop.exe",
    "deepseek-harness.exe",
];

#[cfg(target_os = "macos")]
const HARNESS_EXECUTABLE_NAMES: &[&str] = &[
    "DeepSeek Harness",
    "DeepSeekHarness",
    "DSH Desktop",
    "deepseek-harness",
];

#[cfg(target_os = "linux")]
const HARNESS_EXECUTABLE_NAMES: &[&str] = &[
    "deepseek-harness",
    "DeepSeek Harness",
    "DeepSeekHarness",
    "dsh-desktop",
];

const HARNESS_APPLICATION_NAMES: &[&str] = &[
    "DSH Desktop",
    "DeepSeek Harness",
    "DeepSeekHarness",
    "deepseek-harness",
];

pub fn detect_harness_executable() -> Option<PathBuf> {
    let mut candidates = Vec::new();
    #[cfg(target_os = "windows")]
    {
        if let Some(entry) = web::detect_cli() {
            return Some(entry);
        }
        let mut roots = Vec::new();
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            let local = PathBuf::from(local);
            roots.push(local.join("Programs"));
            roots.push(local);
        }
        for key in ["ProgramFiles", "ProgramFiles(x86)"] {
            if let Some(root) = std::env::var_os(key) {
                roots.push(PathBuf::from(root));
            }
        }
        for root in roots {
            for application in HARNESS_APPLICATION_NAMES {
                let application_root = root.join(application);
                for executable in HARNESS_EXECUTABLE_NAMES {
                    candidates.push(application_root.join(executable));
                    candidates.push(root.join(executable));
                }
            }
        }
        if let Some(path) = std::env::var_os("PATH") {
            for directory in std::env::split_paths(&path) {
                candidates.extend(
                    HARNESS_EXECUTABLE_NAMES
                        .iter()
                        .map(|name| directory.join(name)),
                );
            }
        }
    }
    #[cfg(target_os = "macos")]
    {
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let mut roots = vec![PathBuf::from("/Applications")];
        if let Some(home) = &home {
            roots.push(home.join("Applications"));
        }
        for root in roots {
            for application in HARNESS_APPLICATION_NAMES {
                for executable in HARNESS_EXECUTABLE_NAMES {
                    candidates.push(
                        root.join(format!("{application}.app"))
                            .join("Contents/MacOS")
                            .join(executable),
                    );
                }
            }
        }
    }
    #[cfg(target_os = "linux")]
    {
        let home = std::env::var_os("HOME").map(PathBuf::from);
        if let Some(path) = std::env::var_os("PATH") {
            for directory in std::env::split_paths(&path) {
                candidates.extend(
                    HARNESS_EXECUTABLE_NAMES
                        .iter()
                        .map(|name| directory.join(name)),
                );
            }
        }
        let mut roots = vec![
            PathBuf::from("/opt"),
            PathBuf::from("/usr/lib"),
            PathBuf::from("/usr/local/lib"),
        ];
        if let Some(home) = &home {
            roots.push(home.join(".local/share"));
            roots.push(home.join(".local/bin"));
        }
        for root in roots {
            for application in HARNESS_APPLICATION_NAMES {
                let application_root = root.join(application);
                candidates.extend(
                    HARNESS_EXECUTABLE_NAMES
                        .iter()
                        .map(|name| application_root.join(name)),
                );
                candidates.extend(HARNESS_EXECUTABLE_NAMES.iter().map(|name| root.join(name)));
            }
        }
    }
    candidates
        .into_iter()
        .find(|candidate| is_harness_executable(candidate))
        .and_then(|candidate| candidate.canonicalize().ok())
}

fn is_harness_executable(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path)
            .is_ok_and(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    {
        path.is_file()
    }
}
