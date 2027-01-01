#[allow(dead_code)]
#[path = "../mobile_tests/mod.rs"]
mod mobile_tests;

use anyhow::Result;
use mobile_tests::support::{
    JavaLookup, ensure_dir, path_string, repo_root, resolve_java, run_java, run_javac,
};

fn main() {
    if let Err(error) = run() {
        eprintln!("test-mobile-downloads: {error:#}");
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    let root = repo_root();
    let work = root.join(".tmp/mobile-download-tests");
    ensure_dir(&work)?;
    let javac = resolve_java(&root, "javac", JavaLookup::JavaHomeElseLocalTmpElsePath)?;
    let java = resolve_java(&root, "java", JavaLookup::JavaHomeElseLocalTmpElsePath)?;
    let android_src = root.join("mobile/android/src/io/github/try2love/codexbridge");
    let tests = root.join("mobile/tests");
    let sources = vec![
        tests.join("DirectTransportFixture.java"),
        android_src.join("GatewayURL.java"),
        android_src.join("MobileRelease.java"),
        android_src.join("ArtifactDownload.java"),
        android_src.join("CloudDownloadGrant.java"),
        tests.join("CloudDownloadTests.java"),
        android_src.join("UpdateInstallSession.java"),
        tests.join("UpdateDownloadTests.java"),
        tests.join("UpdateInstallSessionTests.java"),
        tests.join("GatewayUpdateDownloadTests.java"),
        tests.join("ArtifactDownloadTests.java"),
        tests.join("ArtifactRangeTests.java"),
    ];
    run_javac(&javac, &root, &work, true, None, &sources)?;
    for test in [
        "io.github.try2love.codexbridge.CloudDownloadTests",
        "ArtifactDownloadTests",
        "ArtifactRangeTests",
        "UpdateDownloadTests",
        "UpdateInstallSessionTests",
        "GatewayUpdateDownloadTests",
    ] {
        let directory = path_string(&work.join(test));
        run_java(
            &java,
            &root,
            std::slice::from_ref(&work),
            test,
            &["-Dsun.net.http.allowRestrictedHeaders=true"],
            &[directory],
            None,
        )?;
    }
    Ok(())
}
