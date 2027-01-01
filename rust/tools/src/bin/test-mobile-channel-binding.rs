#[allow(dead_code)]
#[path = "../mobile_tests/mod.rs"]
mod mobile_tests;

use anyhow::{Result, anyhow, bail, ensure};
use mobile_tests::fixtures::{
    CHANNEL_BINDING_CONTEXT_JAVA, CHANNEL_BINDING_DEVICE_BINDING_JAVA,
    CHANNEL_BINDING_EVENT_CLIENT_JAVA, CHANNEL_BINDING_SHARED_PREFERENCES_JAVA,
    CHANNEL_BINDING_TESTS_JAVA, JSON_ARRAY_JAVA, JSON_OBJECT_JAVA,
};
use mobile_tests::proof_server::ProofServer;
use mobile_tests::support::{
    JavaLookup, ensure_dir, path_string, read_text, repo_root, require_tool, resolve_java,
    run_java, run_javac, run_path, write_files, write_text,
};
use std::collections::HashSet;
use std::env;
use std::path::PathBuf;
use std::time::Duration;

fn main() {
    if let Err(error) = run() {
        eprintln!("test-mobile-channel-binding: {error:#}");
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    let root = repo_root();
    let work = root.join(".tmp/mobile-channel-binding");
    ensure_dir(&work)?;
    let files: Vec<(&str, String)> = vec![
        (
            "android/content/Context.java",
            CHANNEL_BINDING_CONTEXT_JAVA.to_owned(),
        ),
        (
            "android/content/SharedPreferences.java",
            CHANNEL_BINDING_SHARED_PREFERENCES_JAVA.to_owned(),
        ),
        ("org/json/JSONArray.java", JSON_ARRAY_JAVA.to_owned()),
        ("org/json/JSONObject.java", JSON_OBJECT_JAVA.to_owned()),
        (
            "io/github/try2love/codexbridge/DeviceBinding.java",
            CHANNEL_BINDING_DEVICE_BINDING_JAVA.to_owned(),
        ),
        (
            "io/github/try2love/codexbridge/EventClient.java",
            CHANNEL_BINDING_EVENT_CLIENT_JAVA.to_owned(),
        ),
        (
            "io/github/try2love/codexbridge/ChannelBindingTests.java",
            CHANNEL_BINDING_TESTS_JAVA.to_owned(),
        ),
    ];
    write_files(&work, &files)?;
    let javac = resolve_java(&root, "javac", JavaLookup::RequireJavaHome)?;
    let java = resolve_java(&root, "java", JavaLookup::RequireJavaHome)?;
    let android_src = root.join("mobile/android/src/io/github/try2love/codexbridge");
    let mut sources: Vec<PathBuf> = [
        "GatewayURL.java",
        "ConnectionDiscovery.java",
        "GatewayChannels.java",
    ]
    .iter()
    .map(|name| android_src.join(name))
    .collect();
    sources.extend(files.iter().map(|(name, _)| work.join(name)));
    run_javac(&javac, &root, &work, false, None, &sources)?;
    run_java(
        &java,
        &root,
        std::slice::from_ref(&work),
        "io.github.try2love.codexbridge.ChannelBindingTests",
        &[],
        &[],
        Some(Duration::from_secs(20)),
    )?;

    let fixture_secret = format!("fixture-route-secret-{}", "x".repeat(48));
    let fixture_id = "a".repeat(32);
    let server = ProofServer::start(&fixture_secret, &fixture_id)?;
    let target = server.target();

    let delayed_probe = work.join("io/github/try2love/codexbridge/DelayedProbe.java");
    write_text(
        &delayed_probe,
        r###"package io.github.try2love.codexbridge;public class DelayedProbe {public static void main(String[] a)throws Exception {if(GatewayChannels.proves(a[0],a[1],a[2])!=Boolean.parseBoolean(a[3]))throw new AssertionError("probe identity/budget");}}"###,
    )?;
    run_javac(
        &javac,
        &root,
        &work,
        false,
        Some(&work),
        std::slice::from_ref(&delayed_probe),
    )?;

    let app = read_text(&root.join("mobile/ios/BridgePreview/App.swift"))?;
    let identity_start = app
        .find("enum MobileClientIdentity {")
        .ok_or_else(|| anyhow!("missing MobileClientIdentity"))?;
    let identity_end = app
        .find("\nprivate enum DeviceBinding {")
        .ok_or_else(|| anyhow!("missing DeviceBinding boundary"))?;
    ensure!(
        identity_end > identity_start,
        "MobileClientIdentity boundary precedes declaration"
    );
    let mut swift = String::from("import Foundation\nimport Darwin\n");
    swift.push_str(&app[identity_start..identity_end]);
    swift.push_str(
        r###"
@main struct Probe { static func main() async {let a=CommandLine.arguments;let result=await GatewayChannels.proves(a[1],target:a[2],token:a[3]);precondition(result == (a[4]=="true"))}}"###,
    );
    let swift_probe = work.join("probe.swift");
    write_text(&swift_probe, &swift)?;
    let xcrun = require_tool("xcrun")?;
    let swift_args = vec![
        "swiftc".to_owned(),
        "-parse-as-library".to_owned(),
        "-module-cache-path".to_owned(),
        path_string(&work.join("swift-cache")),
        path_string(&root.join("mobile/ios/BridgePreview/GatewayURL.swift")),
        path_string(&root.join("mobile/ios/BridgePreview/ConnectionDiscovery.swift")),
        path_string(&swift_probe),
        "-o".to_owned(),
        path_string(&work.join("probe")),
    ];
    run_path(&xcrun, &root, &swift_args, "xcrun swiftc", None)?;

    let json_jar = env::var_os("JSON_JAR")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join(".tmp/mobile-tools/json-20240303.jar"));
    if !json_jar.is_file() {
        bail!("Set JSON_JAR to the existing org.json test dependency");
    }
    let probe_binary = work.join("probe");

    for use_swift in [false, true] {
        let run_probe = |expected: bool| -> Result<()> {
            let expected = if expected { "true" } else { "false" }.to_owned();
            let args = vec![
                fixture_id.clone(),
                target.clone(),
                fixture_secret.clone(),
                expected,
            ];
            if use_swift {
                run_path(
                    &probe_binary,
                    &root,
                    &args,
                    "iOS probe",
                    Some(Duration::from_secs(15)),
                )
            } else {
                run_java(
                    &java,
                    &root,
                    &[json_jar.clone(), work.clone()],
                    "io.github.try2love.codexbridge.DelayedProbe",
                    &[],
                    &args,
                    Some(Duration::from_secs(15)),
                )
            }
        };

        server.set_phase(Duration::from_millis(2200), false, false);
        run_probe(true)?;
        server.set_phase(Duration::ZERO, true, false);
        run_probe(false)?;
        server.set_phase(Duration::from_millis(4300), false, false);
        run_probe(true)?;
        let requests = server.requests();
        let unique: HashSet<_> = requests.iter().collect();
        ensure!(
            requests.len() == 2 && unique.len() == 1,
            "Slow confirmation must reuse only this probe challenge"
        );
        server.set_phase(Duration::ZERO, false, true);
        run_probe(false)?;
        ensure!(
            server.requests().len() == 1,
            "A failed proof must not be retried"
        );
        server.set_phase(Duration::ZERO, false, false);
    }

    println!(
        "Android and iOS probes accepted delayed responses, kept one challenge, and rejected forged identity/proof"
    );
    Ok(())
}
