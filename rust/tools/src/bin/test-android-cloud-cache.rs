#[path = "android_checks/host.rs"]
mod host;
fn main() -> anyhow::Result<()> {
    host::main_for(env!("CARGO_BIN_NAME"))
}
