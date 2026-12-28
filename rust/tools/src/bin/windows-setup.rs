#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
mod windows_setup;

#[cfg(windows)]
fn main() -> anyhow::Result<()> {
    windows_setup::run()
}

#[cfg(not(windows))]
fn main() -> anyhow::Result<()> {
    anyhow::bail!("This installer runs only on Windows.")
}
