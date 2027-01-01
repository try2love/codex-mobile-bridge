#[allow(dead_code)]
#[path = "../mobile_tests/mod.rs"]
mod mobile_tests;

use anyhow::Result;
use mobile_tests::fixtures::{
    CLOUD_DIAGNOSTICS_CLIP_DATA_JAVA, CLOUD_DIAGNOSTICS_CLIPBOARD_MANAGER_JAVA,
    CLOUD_DIAGNOSTICS_CLOUD_NATIVE_JAVA, CLOUD_DIAGNOSTICS_CONTEXT_JAVA,
    CLOUD_DIAGNOSTICS_MAIN_ACTIVITY_JAVA, CLOUD_DIAGNOSTICS_MONITOR_SERVICE_JAVA,
    CLOUD_DIAGNOSTICS_POWER_MANAGER_JAVA, CLOUD_DIAGNOSTICS_SYSTEM_CLOCK_JAVA,
};
use mobile_tests::support::{
    JavaLookup, ensure_dir, prepare_json_dependency, repo_root, resolve_java, run_java, run_javac,
    write_files,
};
use std::env;
use std::path::PathBuf;

fn main() {
    if let Err(error) = run() {
        eprintln!("test-mobile-cloud-diagnostics: {error:#}");
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    let root = repo_root();
    let work = root.join(".tmp/mobile-cloud-diagnostics-tests");
    ensure_dir(&work)?;
    let jar = env::var_os("BRIDGE_MOBILE_JSON_JAR")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| work.join("json-20240303.jar"));
    prepare_json_dependency(&root, &jar, true)?;

    let stubs: Vec<(&str, String)> = vec![
        (
            "android/content/Context.java",
            CLOUD_DIAGNOSTICS_CONTEXT_JAVA.to_owned(),
        ),
        (
            "android/content/ClipData.java",
            CLOUD_DIAGNOSTICS_CLIP_DATA_JAVA.to_owned(),
        ),
        (
            "android/content/ClipboardManager.java",
            CLOUD_DIAGNOSTICS_CLIPBOARD_MANAGER_JAVA.to_owned(),
        ),
        (
            "android/os/SystemClock.java",
            CLOUD_DIAGNOSTICS_SYSTEM_CLOCK_JAVA.to_owned(),
        ),
        (
            "android/os/PowerManager.java",
            CLOUD_DIAGNOSTICS_POWER_MANAGER_JAVA.to_owned(),
        ),
        (
            "io/github/try2love/codexbridge/MainActivity.java",
            CLOUD_DIAGNOSTICS_MAIN_ACTIVITY_JAVA.to_owned(),
        ),
        (
            "io/github/try2love/codexbridge/MonitorService.java",
            CLOUD_DIAGNOSTICS_MONITOR_SERVICE_JAVA.to_owned(),
        ),
        (
            "io/github/try2love/codexbridge/CloudNative.java",
            CLOUD_DIAGNOSTICS_CLOUD_NATIVE_JAVA.to_owned(),
        ),
    ];
    write_files(&work, &stubs)?;
    let javac = resolve_java(&root, "javac", JavaLookup::JavaHomeElsePath)?;
    let java = resolve_java(&root, "java", JavaLookup::JavaHomeElsePath)?;
    let mut sources: Vec<PathBuf> = stubs.iter().map(|(name, _)| work.join(name)).collect();
    sources
        .push(root.join("mobile/android/src/io/github/try2love/codexbridge/CloudDiagnostics.java"));
    sources.push(root.join("mobile/tests/CloudDiagnosticTests.java"));
    run_javac(&javac, &root, &work, true, Some(&jar), &sources)?;
    run_java(
        &java,
        &root,
        &[work.clone(), jar],
        "io.github.try2love.codexbridge.CloudDiagnosticTests",
        &[],
        &[],
        None,
    )?;
    Ok(())
}
