#[allow(dead_code)]
#[path = "../mobile_tests/mod.rs"]
mod mobile_tests;

use anyhow::Result;
use mobile_tests::fixtures::{
    EVENTS_APP_UPDATE_NOTIFICATIONS_JAVA, EVENTS_CLOUD_DIAGNOSTICS_JAVA, EVENTS_CLOUD_NATIVE_JAVA,
    EVENTS_CONTEXT_JAVA, EVENTS_COOKIE_MANAGER_JAVA, EVENTS_GATEWAY_CHANNELS_JAVA, EVENTS_LOG_JAVA,
    EVENTS_MOBILE_IDENTITY_JAVA, EVENTS_MOBILE_STRINGS_JAVA, EVENTS_MONITOR_SERVICE_JAVA,
    EVENTS_SHARED_PREFERENCES_JAVA, EVENTS_TASK_NOTIFICATIONS_JAVA,
};
use mobile_tests::support::{
    JavaLookup, ensure_dir, prepare_json_dependency, repo_root, resolve_java, run_java, run_javac,
    write_files,
};
use std::env;
use std::path::PathBuf;

fn main() {
    if let Err(error) = run() {
        eprintln!("test-mobile-events: {error:#}");
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    let root = repo_root();
    let work = env::var_os("BRIDGE_MOBILE_TEST_WORK")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join(".tmp/mobile-inbox-tests"));
    ensure_dir(&work)?;
    let stubs: Vec<(&str, String)> = vec![
        (
            "io/github/try2love/codexbridge/CloudDiagnostics.java",
            EVENTS_CLOUD_DIAGNOSTICS_JAVA.to_owned(),
        ),
        ("android/util/Log.java", EVENTS_LOG_JAVA.to_owned()),
        (
            "android/webkit/CookieManager.java",
            EVENTS_COOKIE_MANAGER_JAVA.to_owned(),
        ),
        (
            "android/content/Context.java",
            EVENTS_CONTEXT_JAVA.to_owned(),
        ),
        (
            "android/content/SharedPreferences.java",
            EVENTS_SHARED_PREFERENCES_JAVA.to_owned(),
        ),
        (
            "io/github/try2love/codexbridge/MobileStrings.java",
            EVENTS_MOBILE_STRINGS_JAVA.to_owned(),
        ),
        (
            "io/github/try2love/codexbridge/GatewayChannels.java",
            EVENTS_GATEWAY_CHANNELS_JAVA.to_owned(),
        ),
        (
            "io/github/try2love/codexbridge/CloudNative.java",
            EVENTS_CLOUD_NATIVE_JAVA.to_owned(),
        ),
        (
            "io/github/try2love/codexbridge/MonitorService.java",
            EVENTS_MONITOR_SERVICE_JAVA.to_owned(),
        ),
        (
            "io/github/try2love/codexbridge/MobileIdentity.java",
            EVENTS_MOBILE_IDENTITY_JAVA.to_owned(),
        ),
        (
            "io/github/try2love/codexbridge/AppUpdateNotifications.java",
            EVENTS_APP_UPDATE_NOTIFICATIONS_JAVA.to_owned(),
        ),
        (
            "io/github/try2love/codexbridge/TaskNotifications.java",
            EVENTS_TASK_NOTIFICATIONS_JAVA.to_owned(),
        ),
    ];
    write_files(&work, &stubs)?;
    let jar = env::var_os("BRIDGE_MOBILE_JSON_JAR")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join(".tmp/mobile-tools/json-20240303.jar"));
    prepare_json_dependency(&root, &jar, true)?;
    let javax = resolve_java(&root, "javac", JavaLookup::JavaHomeElsePath)?;
    let java = resolve_java(&root, "java", JavaLookup::JavaHomeElsePath)?;
    let source = root.join("mobile/android/src/io/github/try2love/codexbridge");
    let mut sources: Vec<PathBuf> = stubs.iter().map(|(name, _)| work.join(name)).collect();
    for name in [
        "NotificationSources",
        "CloudNotificationSources",
        "NotificationReceiver",
        "NotificationCheckpoint",
        "GatewayURL",
        "EventClient",
        "ComputerNotifications",
    ] {
        sources.push(source.join(format!("{name}.java")));
    }
    sources.push(root.join("mobile/tests/MobileEventTests.java"));
    run_javac(&javax, &root, &work, true, Some(&jar), &sources)?;
    run_java(
        &java,
        &root,
        &[work.clone(), jar],
        "io.github.try2love.codexbridge.MobileEventTests",
        &["-Dsun.net.http.allowRestrictedHeaders=true"],
        &[],
        None,
    )?;
    Ok(())
}
