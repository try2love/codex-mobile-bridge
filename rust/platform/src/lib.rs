use serde::Serialize;
use std::net::{IpAddr, Ipv4Addr};

#[cfg(any(windows, target_os = "linux"))]
pub mod antigravity;
#[cfg(windows)]
mod claude_quit;
mod client_install;
#[cfg(windows)]
mod codex_hosted_files;
#[cfg(windows)]
mod codex_hosted_pipe;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub mod codex_hosted_unix;
#[cfg(windows)]
mod codex_launch_environment;
#[cfg(any(windows, test))]
mod codex_normal_quit;
#[cfg(windows)]
mod codex_private;
mod codex_quit;
mod codex_runtime;
mod harness;
mod login_startup;
mod process_generation;
mod process_snapshot;
#[cfg(unix)]
pub mod secure_fs;
#[cfg(target_os = "linux")]
pub mod terminal;
mod verified_file;
pub mod verified_path;
#[cfg(windows)]
pub mod windows_install;
mod wsl;

#[cfg(windows)]
pub use claude_quit::ClaudeDesktopTarget;
pub use client_install::{
    ClientInstallId, ClientInstallProvider, ClientInstallSnapshot, client_install_snapshot,
};
#[cfg(windows)]
pub use client_install::{
    DefaultApplication, WindowsClientInstallRoots, identify_default_application,
    local_application_path, registered_codex_runtime, scan_windows_client_install_snapshot,
};
#[cfg(windows)]
pub use codex_normal_quit::{
    CODEX_DESKTOP_QUIT_PENDING, CodexDesktopLifecycle, check_codex_desktop_quit,
};
pub use codex_quit::{
    CodexQuitOutcome, request_codex_normal_quit, request_codex_normal_quit_checked,
    wait_for_exact_process_exit,
};
#[cfg(target_os = "linux")]
pub use codex_runtime::inspect_linux_codex_socket_owner;
#[cfg(all(windows, target_arch = "x86_64"))]
pub use codex_runtime::{CodexControl, CodexMaintenance};
pub use codex_runtime::{
    CodexDaemonGeneration, CodexSocketOwner, LocalDirectoryIdentity, inspect_codex_socket_owner,
    inspect_local_directory, read_verified_codex_environment,
};
pub use harness::detect_harness_executable;
#[cfg(target_os = "linux")]
pub use harness::linux::{HarnessProgram, HarnessWebProcess};
#[cfg(windows)]
mod windows_local;
#[cfg(windows)]
pub use codex_hosted_files::{HostedFiles, HostedRecord, pin_hosted_image};
#[cfg(windows)]
pub use codex_hosted_pipe::{
    HostedProcess, HostedProcessChain, create_hosted_pipe, current_hosted_process,
    hosted_pipe_name, inspect_hosted_client, inspect_hosted_process, open_hosted_pipe,
    verify_hosted_client,
};
#[cfg(windows)]
pub use codex_launch_environment::{CodexLaunchEnvironment, CodexLaunchValue};
#[cfg(windows)]
mod codex_application;
#[cfg(windows)]
pub use codex_application::{CodexDesktopApplication, CodexDesktopQuitTarget};
#[cfg(windows)]
pub use harness::web::{HarnessProgram, HarnessWebProcess};
#[cfg(windows)]
pub use login_startup::{login_startup_enabled, set_login_startup};
pub use process_generation::process_generation_matches;
#[cfg(feature = "test-process-generation")]
pub use process_generation::test_process_generation;
pub use process_snapshot::{ProcessSnapshot, snapshot_processes_for_executable};
#[cfg(windows)]
pub use process_snapshot::{codex_processes_stopped, other_codex_processes_stopped};
#[cfg(unix)]
pub use secure_fs::local_archive_domain;
#[cfg(windows)]
pub use verified_file::windows_directory_file_id;
pub use verified_file::{open_readonly_file_nofollow, opened_file_path};
pub use wsl::parse_running_distribution_output;
#[cfg(windows)]
pub use wsl::running_distributions;

pub fn open_codex_thread(thread_id: uuid::Uuid) -> std::io::Result<()> {
    if thread_id.is_nil() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "Codex thread identity is missing",
        ));
    }
    open::that(format!("codex://threads/{thread_id}"))
}

#[derive(Serialize)]
pub struct LanInterface {
    pub id: Ipv4Addr,
    pub name: String,
    pub addresses: [Ipv4Addr; 1],
}

pub fn lan_interfaces() -> std::io::Result<Vec<LanInterface>> {
    let mut rows = Vec::new();
    for interface in if_addrs::get_if_addrs()? {
        if let IpAddr::V4(address) = interface.ip()
            && interface.is_oper_up()
            && address.is_private()
            && !interface.is_p2p
        {
            rows.push(LanInterface {
                id: address,
                name: interface.name,
                addresses: [address],
            });
        }
    }
    rows.sort_by_key(|row| row.id);
    rows.dedup_by_key(|row| row.id);
    Ok(rows)
}
