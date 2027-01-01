#[allow(dead_code)]
#[path = "../mobile_tests/mod.rs"]
mod mobile_tests;

use anyhow::Result;
use mobile_tests::fixtures::{
    SESSION_CONTEXT_JAVA, SESSION_COOKIE_MANAGER_JAVA, SESSION_JSON_OBJECT_JAVA,
    SESSION_SHARED_PREFERENCES_JAVA,
};
use mobile_tests::support::{
    JavaLookup, ensure_dir, repo_root, resolve_java, run_java, run_javac, write_files,
};
use std::env;
use std::path::PathBuf;

fn main() {
    if let Err(error) = run() {
        eprintln!("test-mobile-session: {error:#}");
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    let root = repo_root();
    let work = env::var_os("BRIDGE_MOBILE_TEST_WORK")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join(".tmp/mobile-session-tests"));
    ensure_dir(&work)?;
    let stubs: Vec<(&str, String)> = vec![
        // EventClient reports diagnostics; isolate telemetry like the other native fixtures.
        (
            "io/github/try2love/codexbridge/CloudDiagnostics.java",
            "package io.github.try2love.codexbridge;final class CloudDiagnostics {static void record(String stage,String state,long elapsed){}}".to_owned(),
        ),
        (
            "android/webkit/CookieManager.java",
            SESSION_COOKIE_MANAGER_JAVA.to_owned(),
        ),
        (
            "android/content/Context.java",
            SESSION_CONTEXT_JAVA.to_owned(),
        ),
        (
            "android/content/SharedPreferences.java",
            SESSION_SHARED_PREFERENCES_JAVA.to_owned(),
        ),
        (
            "org/json/JSONObject.java",
            SESSION_JSON_OBJECT_JAVA.to_owned(),
        ),
    ];
    write_files(&work, &stubs)?;
    let javac = resolve_java(&root, "javac", JavaLookup::JavaHomeElsePath)?;
    let java = resolve_java(&root, "java", JavaLookup::JavaHomeElsePath)?;
    let source = root.join("mobile/android/src/io/github/try2love/codexbridge");
    let mut sources: Vec<PathBuf> = stubs.iter().map(|(name, _)| work.join(name)).collect();
    sources.push(source.join("GatewayURL.java"));
    sources.push(source.join("EventClient.java"));
    sources.push(root.join("mobile/tests/EventClientTests.java"));
    run_javac(&javac, &root, &work, true, None, &sources)?;
    run_java(
        &java,
        &root,
        std::slice::from_ref(&work),
        "io.github.try2love.codexbridge.EventClientTests",
        &[],
        &[],
        None,
    )?;
    Ok(())
}
