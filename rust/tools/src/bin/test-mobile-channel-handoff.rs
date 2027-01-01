#[allow(dead_code)]
#[path = "../mobile_tests/mod.rs"]
mod mobile_tests;

use anyhow::{Result, anyhow, bail, ensure};
use mobile_tests::fixtures::{
    HANDOFF_CONTEXT_JAVA, HANDOFF_COOKIE_MANAGER_JAVA, HANDOFF_DEVICE_BINDING_JAVA,
    HANDOFF_EVENT_CLIENT_JAVA, HANDOFF_SHARED_PREFERENCES_JAVA, HANDOFF_TOAST_JAVA,
    JSON_ARRAY_JAVA, JSON_OBJECT_JAVA,
};
use mobile_tests::support::{
    JavaLookup, ensure_dir, read_text, repo_root, resolve_java, run_java, run_javac, write_files,
};
use std::env;
use std::time::Duration;

fn main() {
    if let Err(error) = run() {
        eprintln!("test-mobile-channel-handoff: {error:#}");
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    let mut prepare_only = false;
    for argument in env::args().skip(1) {
        match argument.as_str() {
            "--prepare-only" => prepare_only = true,
            "--help" | "-h" => {
                println!(
                    "Prepare or run exact Android moveChannel with JDK-only isolated callbacks."
                );
                return Ok(());
            }
            other => bail!("unrecognized argument: {other}"),
        }
    }

    let root = repo_root();
    let work = root.join(".tmp/android-channel-handoff-tests");
    ensure_dir(&work)?;
    let base = "io/github/try2love/codexbridge/";
    let source_root = root.join("mobile/android/src/io/github/try2love/codexbridge");
    let main_activity = read_text(&source_root.join("MainActivity.java"))?;
    let mut template = read_text(&root.join("mobile/tests/ChannelMoveTests.java"))?;
    for (marker, start, end) in [
        (
            "MOVE_CHANNEL",
            " private boolean moveChannel(",
            " private LinearLayout entryProgress;",
        ),
        (
            "PEER",
            " private static final class Peer{",
            " private Peer pendingPeer;",
        ),
    ] {
        let start_index = main_activity
            .find(start)
            .ok_or_else(|| anyhow!("missing production marker {start:?}"))?;
        let end_offset = main_activity[start_index..]
            .find(end)
            .ok_or_else(|| anyhow!("missing production end marker {end:?}"))?;
        let snippet = main_activity[start_index..start_index + end_offset].trim_end();
        let placeholder = format!(" // PRODUCTION_{marker}");
        template = template.replace(&placeholder, snippet);
    }

    let json_object = JSON_OBJECT_JAVA.replace(
        "public class JSONObject {",
        r###"public class JSONObject {public static String quote(String value){return "\""+value.replace("\\","\\\\").replace("\"","\\\"")+"\"";}"###,
    );
    ensure!(
        json_object != JSON_OBJECT_JAVA,
        "JSONObject fixture is missing its class declaration"
    );
    let mut files: Vec<(String, String)> = vec![
        (
            "org/json/JSONArray.java".to_owned(),
            JSON_ARRAY_JAVA.to_owned(),
        ),
        ("org/json/JSONObject.java".to_owned(), json_object),
        (
            "android/content/Context.java".to_owned(),
            HANDOFF_CONTEXT_JAVA.to_owned(),
        ),
        (
            "android/content/SharedPreferences.java".to_owned(),
            HANDOFF_SHARED_PREFERENCES_JAVA.to_owned(),
        ),
        (
            "android/widget/Toast.java".to_owned(),
            HANDOFF_TOAST_JAVA.to_owned(),
        ),
        (
            "android/webkit/CookieManager.java".to_owned(),
            HANDOFF_COOKIE_MANAGER_JAVA.to_owned(),
        ),
        (
            format!("{base}DeviceBinding.java"),
            HANDOFF_DEVICE_BINDING_JAVA.to_owned(),
        ),
        (
            format!("{base}EventClient.java"),
            HANDOFF_EVENT_CLIENT_JAVA.to_owned(),
        ),
        (format!("{base}ChannelMoveTests.java"), template),
    ];
    for name in [
        "GatewayURL.java",
        "ConnectionDiscovery.java",
        "GatewayChannels.java",
        "BindingSelection.java",
    ] {
        files.push((format!("{base}{name}"), read_text(&source_root.join(name))?));
    }
    write_files(&work, &files)?;

    if prepare_only {
        println!("prepared exact Android methods; no Java process or network started");
        return Ok(());
    }

    let javac = resolve_java(&root, "javac", JavaLookup::RequireJavaHome)?;
    let java = resolve_java(&root, "java", JavaLookup::RequireJavaHome)?;
    let classes = work.join("classes");
    ensure_dir(&classes)?;
    let sources: Vec<_> = files.iter().map(|(name, _)| work.join(name)).collect();
    run_javac(&javac, &root, &classes, false, None, &sources)?;
    run_java(
        &java,
        &root,
        &[classes],
        "io.github.try2love.codexbridge.ChannelMoveTests",
        &[],
        &[],
        Some(Duration::from_secs(20)),
    )?;
    Ok(())
}
