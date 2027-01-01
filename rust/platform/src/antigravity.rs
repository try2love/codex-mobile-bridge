//! Ownership checks for a locally advertised Antigravity service. The caller
//! supplies candidate ports from the native log, never a network address.
#[cfg(target_os = "linux")]
mod linux;
#[cfg(windows)]
mod windows;

use anyhow::{Result, ensure};
use serde::Deserialize;
use std::collections::BTreeSet;

#[cfg(target_os = "linux")]
use linux as native;
#[cfg(windows)]
use windows as native;

pub(crate) const CLI_RELEASES: [&str; 2] = [
    "https://antigravity-cli-auto-updater-974169037036.us-central1.run.app",
    "https://storage.googleapis.com/antigravity-public/antigravity-cli",
];

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CliVersion {
    schema_version: u32,
    release_base_url: String,
    size: u64,
    ino: u64,
    mtime_ms: f64,
    sha512: String,
}

impl CliVersion {
    pub(crate) fn expected_digest(
        self,
        size: u64,
        index: u64,
        modified: std::time::Duration,
    ) -> Option<String> {
        (self.schema_version == 1
            && CLI_RELEASES.contains(&self.release_base_url.as_str())
            && self.size == size
            && (1..=1024 * 1024 * 1024).contains(&size)
            && (self.ino == 0 || self.ino == index)
            && (self.mtime_ms - modified.as_secs_f64() * 1000.).abs() <= 2000.
            && self.sha512.len() == 128
            && self.sha512.bytes().all(|digit| digit.is_ascii_hexdigit()))
        .then(|| self.sha512.to_ascii_lowercase())
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct Server {
    owner: native::Owner,
    port: u16,
}

impl Server {
    pub fn port(&self) -> u16 {
        self.port
    }
}

pub fn inspect(
    pid: u32,
    folder: &str,
    cli_ports: &BTreeSet<u16>,
    gui_ports: &BTreeSet<u16>,
) -> Result<Server> {
    ensure!(
        pid != 0
            && matches!(
                folder,
                "antigravity" | "antigravity-cli" | "antigravity-ide"
            )
    );
    let (owner, cli) = native::owner(pid, folder)?;
    let candidates = if cli { cli_ports } else { gui_ports };
    ensure!(!candidates.is_empty() && candidates.len() <= 32);
    let ports = native::owned_ports(pid, candidates)?;
    ensure!(ports.len() == 1 && ports[0] >= 1024, "原生监听不唯一");
    ensure!(native::owner(pid, folder)?.0 == owner, "原生进程已变化");
    Ok(Server {
        owner,
        port: ports[0],
    })
}

fn matches_folder(args: &[String], folder: &str) -> bool {
    let mut values = args.iter().enumerate().skip(1).filter_map(|(index, arg)| {
        if arg == "--app_data_dir" {
            Some(args.get(index + 1).map_or("", String::as_str))
        } else {
            arg.strip_prefix("--app_data_dir=")
        }
    });
    values.next() == Some(folder) && values.next().is_none()
}

#[cfg(test)]
mod tests {
    #[test]
    fn requires_one_matching_surface() {
        let valid = |args: &str| {
            super::matches_folder(
                &args
                    .split_whitespace()
                    .map(String::from)
                    .collect::<Vec<_>>(),
                "antigravity",
            )
        };
        assert!(valid("agy --hub --app_data_dir=antigravity"));
        assert!(valid("agy --app_data_dir antigravity"));
        assert!(!valid("agy --app_data_dir=antigravity-ide"));
        assert!(!valid("agy --app_data_dir antigravity --app_data_dir"));
        assert!(!valid(
            "agy --app_data_dir=antigravity --app_data_dir=antigravity"
        ));
    }
}
