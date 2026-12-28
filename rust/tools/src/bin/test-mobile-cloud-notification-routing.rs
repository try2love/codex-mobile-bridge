#[allow(dead_code)]
#[path = "../mobile_tests/mod.rs"]
mod mobile_tests;

use anyhow::{Context, Result, bail};
use mobile_tests::fixtures::{CLOUD_ROUTING_SWIFT, CLOUD_ROUTING_TESTS_JAVA};
use mobile_tests::support::{
    JavaLookup, ensure_dir, method_with_braces, path_string, read_text, repo_root, require_tool,
    resolve_java, run_java, run_javac, run_path, verify_json_dependency, write_text,
};
use std::env;
use std::path::PathBuf;

fn main() {
    if let Err(error) = run() {
        eprintln!("test-mobile-cloud-notification-routing: {error:#}");
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    let root = repo_root();
    let work = env::var_os("BRIDGE_MOBILE_TEST_WORK")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join(".tmp/mobile-cloud-notification-routing"));
    ensure_dir(&work)?;
    let source_root = root.join("mobile/android/src/io/github/try2love/codexbridge");
    let android = read_text(&source_root.join("MainActivity.java"))?;
    let mut methods = Vec::new();
    for signature in [
        " boolean openCloudNotification(String address,String thread,String host){",
        " boolean openCloudNotification(String address,String thread,String host,String provider){",
        " private boolean currentCloudWorkbench(",
        " private boolean reuseCloudChat(",
    ] {
        methods.push(method_with_braces(&android, signature)?);
    }
    let android_methods = methods.join("\n");
    let java = CLOUD_ROUTING_TESTS_JAVA.replace("METHOD", &android_methods);
    write_text(&work.join("CloudRoutingTests.java"), &java)?;

    let jar = env::var_os("BRIDGE_MOBILE_JSON_JAR")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join(".tmp/mobile-tools/json-20240303.jar"));
    if !jar.is_file() {
        bail!("Set BRIDGE_MOBILE_JSON_JAR to the existing pinned org.json test fixture.");
    }
    verify_json_dependency(&root, &jar)?;
    let javac = resolve_java(&root, "javac", JavaLookup::RequireJavaHome)?;
    let java_tool = resolve_java(&root, "java", JavaLookup::RequireJavaHome)?;
    let sources = vec![
        source_root.join("GatewayURL.java"),
        source_root.join("CloudDownloadGrant.java"),
        work.join("CloudRoutingTests.java"),
    ];
    run_javac(&javac, &root, &work, true, Some(&jar), &sources)?;
    run_java(
        &java_tool,
        &root,
        &[work.clone(), jar],
        "io.github.try2love.codexbridge.CloudRoutingTests",
        &[],
        &[],
        None,
    )?;

    let ios = read_text(&root.join("mobile/ios/BridgePreview/App.swift"))?;
    let notification_method = method_with_braces(&ios, "    func openNotification(")?;
    let swift = CLOUD_ROUTING_SWIFT.replace("METHOD", &notification_method);
    write_text(&work.join("main.swift"), &swift)?;
    let xcrun = require_tool("xcrun")?;
    let ios_binary = work.join("ios-routing");
    let swift_args = vec![
        "swiftc".to_owned(),
        "-module-cache-path".to_owned(),
        path_string(&work.join("cache")),
        path_string(&root.join("mobile/ios/BridgePreview/GatewayURL.swift")),
        path_string(&work.join("main.swift")),
        "-o".to_owned(),
        path_string(&ios_binary),
    ];
    run_path(&xcrun, &root, &swift_args, "xcrun swiftc", None)?;
    run_path(&ios_binary, &root, &[], "iOS notification routing", None)
        .context("run compiled iOS notification routing probe")?;
    Ok(())
}
