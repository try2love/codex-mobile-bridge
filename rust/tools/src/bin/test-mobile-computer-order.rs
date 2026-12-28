#[allow(dead_code)]
#[path = "../mobile_tests/mod.rs"]
mod mobile_tests;

use anyhow::{Result, anyhow};
use mobile_tests::fixtures::{COMPUTER_ORDER_SWIFT, COMPUTER_ORDER_TESTS_JAVA};
use mobile_tests::support::{
    JavaLookup, ensure_dir, path_string, read_text, repo_root, require_tool, resolve_java,
    run_java, run_javac, run_path, section, write_text,
};

fn main() {
    if let Err(error) = run() {
        eprintln!("test-mobile-computer-order: {error:#}");
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    let root = repo_root();
    let work = root.join(".tmp/mobile-computer-order");
    ensure_dir(&work)?;
    let javac = resolve_java(&root, "javac", JavaLookup::JavaHomeElseLocalMobile)?;
    let java = resolve_java(&root, "java", JavaLookup::JavaHomeElseLocalMobile)?;

    let android = read_text(
        &root.join("mobile/android/src/io/github/try2love/codexbridge/MainActivity.java"),
    )?;
    let mut methods = Vec::new();
    for prefix in [
        "String computerRecencyKey(",
        "long lastConnected(",
        "void requestConnection(",
        "void rememberSuccessfulConnection(",
        "void sortHomeComputers(",
        "List<String> recentComputers(",
    ] {
        let line = android
            .lines()
            .map(str::trim)
            .find(|line| line.starts_with(prefix))
            .ok_or_else(|| anyhow!("missing Android method {prefix}"))?;
        methods.push(line.to_owned());
    }
    let java_source = COMPUTER_ORDER_TESTS_JAVA.replace("METHODS", &methods.join("\n"));
    let generated_java = work.join("ComputerOrderTests.java");
    write_text(&generated_java, &java_source)?;
    run_javac(
        &javac,
        &root,
        &work,
        false,
        None,
        std::slice::from_ref(&generated_java),
    )?;
    run_java(
        &java,
        &root,
        std::slice::from_ref(&work),
        "ComputerOrderTests",
        &[],
        &[],
        None,
    )?;

    let ios = read_text(&root.join("mobile/ios/BridgePreview/App.swift"))?;
    let helpers = section(
        &ios,
        "    private var pendingRecentConnection: String?",
        "    private func renderHomeComputers()",
    )?
    .replace("private ", "");
    let cloud_source = read_text(&root.join("mobile/ios/BridgePreview/CloudAccount.swift"))?;
    let archive_helper = section(
        &cloud_source,
        "    static func isArchiveOrigin(",
        "    init?(value:",
    )?;
    let swift_source = COMPUTER_ORDER_SWIFT
        .replace("HELPERS", &helpers)
        .replace("ARCHIVE_HELPER", &archive_helper);
    write_text(&work.join("main.swift"), &swift_source)?;
    let xcrun = require_tool("xcrun")?;
    let swift_binary = work.join("swift-tests");
    let swift_args = vec![
        "swiftc".to_owned(),
        "-module-cache-path".to_owned(),
        path_string(&work.join("cache")),
        path_string(&work.join("main.swift")),
        "-o".to_owned(),
        path_string(&swift_binary),
    ];
    run_path(&xcrun, &root, &swift_args, "xcrun swiftc", None)?;
    run_path(&swift_binary, &root, &[], "iOS computer ordering", None)?;
    Ok(())
}
