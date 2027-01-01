#[allow(dead_code)]
#[path = "../mobile_tests/mod.rs"]
mod mobile_tests;

use anyhow::{Result, ensure};
use mobile_tests::fixtures::{NOTIFICATION_PERMISSIONS_JAVA, NOTIFICATION_PERMISSIONS_SWIFT};
use mobile_tests::support::{
    JavaLookup, ensure_dir, path_string, read_text, repo_root, require_tool, resolve_java,
    run_java, run_javac, run_path, section, write_text,
};
use std::env;

fn main() {
    if let Err(error) = run() {
        eprintln!("test-mobile-notification-permissions: {error:#}");
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    let root = repo_root();
    let work = root.join(".tmp/mobile-notification-permissions");
    ensure_dir(&work)?;
    let android = read_text(
        &root.join("mobile/android/src/io/github/try2love/codexbridge/MainActivity.java"),
    )?;
    let monitor = read_text(
        &root.join("mobile/android/src/io/github/try2love/codexbridge/TaskNotifications.java"),
    )?;
    ensure!(
        android.contains("root.post(this::requestStartupNotifications)"),
        "Android startup must register notification permission request"
    );
    let methods_section = section(
        &android,
        " void toggleBackgroundNotifications()",
        " void testNotification()",
    )?
    .replace("SharedPreferences.Editor edit", "Prefs edit");
    let permission_result = android
        .lines()
        .find(|line| line.contains("public void onRequestPermissionsResult("))
        .ok_or_else(|| anyhow::anyhow!("missing onRequestPermissionsResult"))?;
    let methods = format!("{methods_section}{permission_result}");
    let channel = section(&monitor, " static void createChannel(", "\n}")?
        .replace("android.media.AudioAttributes", "AudioAttributes")
        .replace("android.provider.Settings", "Settings");
    let java = NOTIFICATION_PERMISSIONS_JAVA
        .replace("CHANNEL", &channel)
        .replace("METHODS", &methods);
    let generated_java = work.join("NotificationPermissions.java");
    write_text(&generated_java, &java)?;
    let javac = resolve_java(&root, "javac", JavaLookup::JavaHomeElseLocalTmp)?;
    let java_tool = resolve_java(&root, "java", JavaLookup::JavaHomeElseLocalTmp)?;
    run_javac(
        &javac,
        &root,
        &work,
        true,
        None,
        std::slice::from_ref(&generated_java),
    )?;
    run_java(
        &java_tool,
        &root,
        std::slice::from_ref(&work),
        "NotificationPermissions",
        &[],
        &[],
        None,
    )?;

    if env::args()
        .skip(1)
        .any(|argument| argument == "--android-only")
    {
        return Ok(());
    }

    let ios = read_text(&root.join("mobile/ios/BridgePreview/App.swift"))?;
    let lifecycle = section(
        &ios,
        "    override func viewDidAppear(",
        "    override func viewDidLayoutSubviews()",
    )?;
    ensure!(
        lifecycle.contains("requestStartupNotifications()"),
        "iOS startup must request notification permission"
    );
    ensure!(
        ios.contains("completion([.banner, .sound])") && ios.contains("content.sound = .default"),
        "iOS notification presentation must keep banner and sound defaults"
    );
    let methods = section(
        &ios,
        "    private func requestStartupNotifications()",
        "    private func currentTask(",
    )?
    .replace("private func", "func");
    let swift = NOTIFICATION_PERMISSIONS_SWIFT.replace("METHODS", &methods);
    write_text(&work.join("main.swift"), &swift)?;
    let xcrun = require_tool("xcrun")?;
    let ios_binary = work.join("ios-permissions");
    let swift_args = vec![
        "swiftc".to_owned(),
        "-module-cache-path".to_owned(),
        path_string(&work.join("swift-cache")),
        path_string(&work.join("main.swift")),
        "-o".to_owned(),
        path_string(&ios_binary),
    ];
    run_path(&xcrun, &root, &swift_args, "xcrun swiftc", None)?;
    run_path(
        &ios_binary,
        &root,
        &[],
        "iOS notification permissions",
        None,
    )?;
    Ok(())
}
