#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(test)]
mod account_switch;
mod account_switch_admission;
mod client_inventory;
mod client_profiles;
mod confirmation;
mod desktop;
mod harness;
mod lifecycle;
mod profile_path;
mod remote;
mod tray;
mod updates;
use bridge_platform::verified_path;
#[cfg(windows)]
mod wsl_profiles;
#[cfg(any(windows, target_os = "macos", target_os = "linux"))]
mod zcode_login_window;
mod zcode_mid;

fn main() -> anyhow::Result<()> {
    desktop::run()
}
