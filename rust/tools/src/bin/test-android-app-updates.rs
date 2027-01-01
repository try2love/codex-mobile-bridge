#[path = "android_checks/device.rs"]
mod device;
fn main() -> anyhow::Result<()> {
    device::main_for(env!("CARGO_BIN_NAME"))
}
