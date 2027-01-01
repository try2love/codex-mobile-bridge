#[allow(dead_code)]
#[path = "../mobile_tests/mod.rs"]
mod mobile_tests;

use anyhow::Result;
use mobile_tests::fixtures::{
    DISCOVERY_EVENT_CLIENT_JAVA, DISCOVERY_JSON_ARRAY_JAVA, DISCOVERY_JSON_OBJECT_JAVA,
    DISCOVERY_SWIFT_SOURCE, DISCOVERY_TESTS_JAVA,
};
use mobile_tests::support::{
    JavaLookup, ensure_dir, hmac_sha256_hex, json_quote, path_string, repo_root, require_tool,
    resolve_java, run_java, run_javac, run_path, sha256_hex, write_files, write_text,
};
use std::path::PathBuf;

fn main() {
    if let Err(error) = run() {
        eprintln!("test-mobile-discovery: {error:#}");
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    let root = repo_root();
    let work = root.join(".tmp/mobile-discovery-tests");
    ensure_dir(&work)?;
    let files: Vec<(&str, String)> = vec![
        (
            "org/json/JSONObject.java",
            DISCOVERY_JSON_OBJECT_JAVA.to_owned(),
        ),
        (
            "org/json/JSONArray.java",
            DISCOVERY_JSON_ARRAY_JAVA.to_owned(),
        ),
        (
            "io/github/try2love/codexbridge/EventClient.java",
            DISCOVERY_EVENT_CLIENT_JAVA.to_owned(),
        ),
        (
            "io/github/try2love/codexbridge/DiscoveryTests.java",
            DISCOVERY_TESTS_JAVA.to_owned(),
        ),
    ];
    write_files(&work, &files)?;
    let javac = resolve_java(&root, "javac", JavaLookup::JavaHomeElseLocalTmp)?;
    let java = resolve_java(&root, "java", JavaLookup::JavaHomeElseLocalTmp)?;
    let source = root.join("mobile/android/src/io/github/try2love/codexbridge");
    let mut sources: Vec<PathBuf> = vec![
        source.join("GatewayURL.java"),
        source.join("ConnectionDiscovery.java"),
    ];
    sources.extend(files.iter().map(|(name, _)| work.join(name)));
    run_javac(&javac, &root, &work, false, None, &sources)?;
    run_java(
        &java,
        &root,
        std::slice::from_ref(&work),
        "io.github.try2love.codexbridge.DiscoveryTests",
        &[],
        &[],
        None,
    )?;

    let key = sha256_hex(b"fixture-mobile-cookie");
    let device = "a".repeat(32);
    let nonce = "1".repeat(64);
    let target = "https://next.example";
    let code = hmac_sha256_hex(
        key.as_bytes(),
        format!("{device}\n{target}\n{nonce}").as_bytes(),
    );
    let mut swift = DISCOVERY_SWIFT_SOURCE.to_owned();
    for (placeholder, value) in [
        ("KEY", key.as_str()),
        ("DEVICE", device.as_str()),
        ("TARGET", target),
        ("NONCE", nonce.as_str()),
        ("CODE", code.as_str()),
    ] {
        swift = swift.replace(placeholder, &json_quote(value));
    }
    write_text(&work.join("main.swift"), &swift)?;
    let xcrun = require_tool("xcrun")?;
    let swift_binary = work.join("swift-tests");
    let swift_args = vec![
        "swiftc".to_owned(),
        "-parse-as-library".to_owned(),
        "-module-cache-path".to_owned(),
        path_string(&work.join("cache")),
        path_string(&root.join("mobile/ios/BridgePreview/GatewayURL.swift")),
        path_string(&root.join("mobile/ios/BridgePreview/ConnectionDiscovery.swift")),
        path_string(&work.join("main.swift")),
        "-o".to_owned(),
        path_string(&swift_binary),
    ];
    run_path(&xcrun, &root, &swift_args, "xcrun swiftc", None)?;
    run_path(&swift_binary, &root, &[], "iOS discovery", None)?;
    Ok(())
}
