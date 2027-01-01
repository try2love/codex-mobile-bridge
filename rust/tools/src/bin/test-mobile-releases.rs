#[allow(dead_code)]
#[path = "../mobile_tests/mod.rs"]
mod mobile_tests;

use anyhow::Result;
use mobile_tests::support::{
    JavaLookup, ensure_dir, path_string, repo_root, require_tool, resolve_java, run_java,
    run_javac, run_path,
};

fn main() {
    if let Err(error) = run() {
        eprintln!("test-mobile-releases: {error:#}");
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    let root = repo_root();
    let work = root.join(".tmp/mobile-release-tests");
    ensure_dir(&work)?;
    let javac = resolve_java(&root, "javac", JavaLookup::LocalTmpElsePath)?;
    let java = resolve_java(&root, "java", JavaLookup::LocalTmpElsePath)?;
    let sources = vec![
        root.join("mobile/android/src/io/github/try2love/codexbridge/MobileRelease.java"),
        root.join("mobile/tests/MobileReleaseTests.java"),
    ];
    run_javac(&javac, &root, &work, false, None, &sources)?;
    run_java(
        &java,
        &root,
        std::slice::from_ref(&work),
        "MobileReleaseTests",
        &[],
        &[],
        None,
    )?;
    if cfg!(target_os = "macos") {
        let xcrun = require_tool("xcrun")?;
        let swift_binary = work.join("swift-tests");
        let swift_args = vec![
            "swiftc".to_owned(),
            "-module-cache-path".to_owned(),
            path_string(&work.join("cache")),
            path_string(&root.join("mobile/ios/BridgePreview/MobileRelease.swift")),
            path_string(&root.join("mobile/tests/MobileReleaseTests.swift")),
            "-o".to_owned(),
            path_string(&swift_binary),
        ];
        run_path(&xcrun, &root, &swift_args, "xcrun swiftc", None)?;
        run_path(&swift_binary, &root, &[], "iOS mobile release tests", None)?;
    }
    Ok(())
}
