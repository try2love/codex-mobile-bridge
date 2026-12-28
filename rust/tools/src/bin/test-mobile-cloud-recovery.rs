#[allow(dead_code)]
#[path = "../mobile_tests/mod.rs"]
mod mobile_tests;

use anyhow::Result;
use mobile_tests::fixtures::CLOUD_RECOVERY_TESTS_JAVA;
use mobile_tests::support::{
    JavaLookup, ensure_dir, repo_root, resolve_java, run_java, run_javac, write_text,
};
use std::env;
use std::path::PathBuf;

fn main() {
    if let Err(error) = run() {
        eprintln!("test-mobile-cloud-recovery: {error:#}");
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    let root = repo_root();
    let work = env::var_os("BRIDGE_MOBILE_TEST_WORK")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join(".tmp/mobile-cloud-recovery"));
    ensure_dir(&work)?;
    let source =
        root.join("mobile/android/src/io/github/try2love/codexbridge/CloudNetworkRecovery.java");
    let generated = work.join("CloudRecoveryTests.java");
    write_text(&generated, CLOUD_RECOVERY_TESTS_JAVA)?;
    let javac = resolve_java(&root, "javac", JavaLookup::RequireJavaHome)?;
    let java = resolve_java(&root, "java", JavaLookup::RequireJavaHome)?;
    run_javac(&javac, &root, &work, true, None, &[source, generated])?;
    run_java(
        &java,
        &root,
        std::slice::from_ref(&work),
        "io.github.try2love.codexbridge.CloudRecoveryTests",
        &[],
        &[],
        None,
    )?;
    Ok(())
}
