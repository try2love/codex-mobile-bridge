//! Explicit native fixture; it is never included in desktop packages.
#[cfg(any(windows, target_os = "macos", target_os = "linux"))]
use bridge_platform::verified_path;

// Reuse the production window, flow, MID and storage implementation. The
// fixture exercises only the login subset of these modules.
#[cfg(any(windows, target_os = "macos", target_os = "linux"))]
#[path = "zcode-login-native/fixture.rs"]
mod fixture;
#[cfg(any(windows, target_os = "macos", target_os = "linux"))]
#[allow(dead_code)]
#[path = "../src/zcode_login_window.rs"]
mod zcode_login_window;
#[cfg(any(windows, target_os = "macos", target_os = "linux"))]
#[allow(dead_code)]
#[path = "../src/zcode_mid.rs"]
mod zcode_mid;

fn main() -> anyhow::Result<()> {
    #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
    {
        fixture::run()
    }
    #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
    anyhow::bail!("ZCode native login fixture requires a desktop platform")
}
