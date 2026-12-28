//! Build the unsigned Harmony package on an ephemeral GitHub Linux runner.
#[allow(dead_code)]
#[path = "build_dependencies.rs"]
mod build_dependencies;
#[allow(dead_code)]
#[path = "mobile_zip/mod.rs"]
mod mobile_zip;

use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use serde_json::Value;
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};
use url::Url;

#[derive(Debug, Deserialize)]
struct PlatformPackage {
    #[serde(rename = "downloadUrl")]
    download_url: String,
    sha256: String,
    #[serde(rename = "packageName")]
    package_name: String,
}

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn ensure_ephemeral_github_runner(
    github_actions: Option<&str>,
    runner_env: Option<&str>,
) -> Result<()> {
    ensure!(
        github_actions == Some("true") && runner_env == Some("github-hosted"),
        "This SDK setup is restricted to ephemeral GitHub-hosted runners"
    );
    Ok(())
}

fn validate_sdk_metadata(raw_metadata: &[u8], sdk: &build_dependencies::Entry) -> Result<String> {
    let tools_version = sdk
        .version
        .as_deref()
        .context("missing version in harmony-commandline-tools lock")?;
    let expected_host = sdk
        .download_host
        .as_deref()
        .context("missing downloadHost in harmony-commandline-tools lock")?;
    let root: Value =
        serde_json::from_slice(raw_metadata).context("invalid Harmony SDK metadata JSON")?;
    let pkg: PlatformPackage = serde_json::from_value(root["platforms"]["linux-x64"].clone())
        .context("Unexpected Harmony SDK distribution metadata")?;
    let parsed =
        Url::parse(&pkg.download_url).context("Unexpected Harmony SDK distribution metadata")?;
    let expected_pkg = format!("commandline-tools-linux-x64-{tools_version}.zip");
    if parsed.scheme() != "https"
        || parsed.host_str() != Some(expected_host)
        || pkg.sha256 != sdk.sha256
        || pkg.package_name != expected_pkg
    {
        bail!("Unexpected Harmony SDK distribution metadata");
    }
    Ok(pkg.download_url)
}

fn find_hvigor_tools_root(extracted: &Path) -> Result<PathBuf> {
    for file in mobile_zip::collect_files_sorted(extracted)? {
        if file.ends_with("bin/hvigorw") {
            let root = file
                .parent()
                .and_then(Path::parent)
                .context("unexpected hvigorw parent layout")?;
            return Ok(root.to_owned());
        }
    }
    bail!("Missing bin/hvigorw in unpacked Harmony Command Line Tools")
}

fn curl_download(
    url: &str,
    destination: &Path,
    timeout_secs: u32,
    huawei_headers: bool,
) -> Result<()> {
    ensure!(url.starts_with("https://"), "expected HTTPS URL: {url}");
    let mut cmd = Command::new("curl");
    cmd.args([
        "-q",
        "--fail",
        "--location",
        "--silent",
        "--show-error",
        "--proto",
        "=https",
        "--proto-redir",
        "=https",
        "--max-time",
        &timeout_secs.to_string(),
    ]);
    if huawei_headers {
        cmd.args(["-A", "Mozilla/5.0", "-e", "https://developer.huawei.com/"]);
    }
    cmd.arg("--output").arg(destination).arg("--url").arg(url);
    let status = cmd.status().context("failed to run curl")?;
    ensure!(status.success(), "curl failed for {url} with {status}");
    Ok(())
}

fn main() -> Result<()> {
    if env::args()
        .skip(1)
        .any(|a| matches!(a.as_str(), "-h" | "--help"))
    {
        println!("Usage: ci-harmony-build");
        return Ok(());
    }
    ensure_ephemeral_github_runner(
        env::var("GITHUB_ACTIONS").ok().as_deref(),
        env::var("RUNNER_ENVIRONMENT").ok().as_deref(),
    )?;

    let root = repo_root();
    let manifest = build_dependencies::manifest_path();
    let sdk = build_dependencies::load_entry(&manifest, "harmony-commandline-tools")?;
    let metadata_url = sdk
        .metadata_url
        .as_deref()
        .context("missing metadataUrl for harmony-commandline-tools")?;

    let work = root.join(".tmp/harmony-ci");
    fs::create_dir_all(&work)?;
    let metadata_file = work.join("metadata.json");
    curl_download(metadata_url, &metadata_file, 30, false)?;
    let download_url = validate_sdk_metadata(&fs::read(&metadata_file)?, &sdk)?;

    let archive = work.join("tools.zip");
    curl_download(&download_url, &archive, 120, true)?;
    build_dependencies::verify_with_manifest(&manifest, "harmony-commandline-tools", &archive)?;

    let unpacked = work.join("tools");
    let status = Command::new("unzip")
        .arg("-q")
        .arg(&archive)
        .arg("-d")
        .arg(&unpacked)
        .status()
        .context("failed to run unzip")?;
    ensure!(status.success(), "unzip failed with {status}");
    fs::remove_file(&archive)?;

    let tools = find_hvigor_tools_root(&unpacked)?;

    let with_ci_env = |cmd: &mut Command| {
        cmd.current_dir(&root)
            .env("RUSTUP_TOOLCHAIN", "1.95.0")
            .env("CARGO_BUILD_JOBS", "2")
            .env("CARGO_TARGET_DIR", work.join("target"))
            .env("BRIDGE_MOBILE_CLOUD_WORK", work.join("cloud-work"));
    };

    let mut rustup = Command::new("rustup");
    with_ci_env(&mut rustup);
    let status = rustup
        .args([
            "toolchain",
            "install",
            "1.95.0",
            "--profile",
            "minimal",
            "--target",
            "aarch64-unknown-linux-ohos",
        ])
        .status()
        .context("failed to run rustup")?;
    ensure!(
        status.success(),
        "rustup toolchain install failed: {status}"
    );

    let sibling_harmony = env::current_exe()?
        .with_file_name(format!("build-mobile-harmony{}", env::consts::EXE_SUFFIX));
    let mut build_cmd = if sibling_harmony.is_file() {
        Command::new(sibling_harmony)
    } else {
        let mut c = Command::new("cargo");
        c.args([
            "run",
            "--locked",
            "-p",
            "bridge-tools",
            "--bin",
            "build-mobile-harmony",
            "--",
        ]);
        c
    };
    with_ci_env(&mut build_cmd);
    let status = build_cmd
        .arg("--tools")
        .arg(&tools)
        .arg("--work-dir")
        .arg(work.join("build"))
        .arg("--output-dir")
        .arg(work.join("artifacts"))
        .status()
        .context("failed to run build-mobile-harmony")?;
    ensure!(status.success(), "build-mobile-harmony failed: {status}");

    let sibling_privacy = env::current_exe()?
        .with_file_name(format!("check-artifact-privacy{}", env::consts::EXE_SUFFIX));
    let mut privacy_cmd = if sibling_privacy.is_file() {
        Command::new(sibling_privacy)
    } else {
        let mut c = Command::new("cargo");
        c.args([
            "run",
            "--locked",
            "--quiet",
            "-p",
            "bridge-tools",
            "--bin",
            "check-artifact-privacy",
            "--",
        ]);
        c
    };
    with_ci_env(&mut privacy_cmd);
    let status = privacy_cmd
        .arg(work.join("artifacts"))
        .arg("--report")
        .arg(work.join("privacy.json"))
        .status()
        .context("failed to run check-artifact-privacy")?;
    ensure!(status.success(), "check-artifact-privacy failed: {status}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn restricts_sdk_setup_to_ephemeral_github_hosted_runners() {
        assert!(ensure_ephemeral_github_runner(None, None).is_err());
        assert!(ensure_ephemeral_github_runner(Some("true"), Some("self-hosted")).is_err());
        assert!(ensure_ephemeral_github_runner(Some("false"), Some("github-hosted")).is_err());
        assert!(ensure_ephemeral_github_runner(Some("true"), Some("github-hosted")).is_ok());
    }

    #[test]
    fn validates_frozen_sdk_distribution_metadata_and_locates_hvigor_root() -> Result<()> {
        let sdk = build_dependencies::load_entry(
            &build_dependencies::manifest_path(),
            "harmony-commandline-tools",
        )?;
        let version = sdk.version.clone().unwrap();
        let host = sdk.download_host.clone().unwrap();
        let valid_url = format!("https://{host}/path/commandline-tools-linux-x64-{version}.zip");

        let valid_meta = json!({
            "platforms": {
                "linux-x64": {
                    "downloadUrl": valid_url,
                    "sha256": sdk.sha256,
                    "packageName": format!("commandline-tools-linux-x64-{version}.zip")
                }
            }
        });
        assert_eq!(
            validate_sdk_metadata(&serde_json::to_vec(&valid_meta)?, &sdk)?,
            valid_url
        );

        for bad in [
            json!({
                "platforms": {
                    "linux-x64": {
                        "downloadUrl": format!("http://{host}/pkg.zip"),
                        "sha256": sdk.sha256,
                        "packageName": format!("commandline-tools-linux-x64-{version}.zip")
                    }
                }
            }),
            json!({
                "platforms": {
                    "linux-x64": {
                        "downloadUrl": "https://evil.example/pkg.zip",
                        "sha256": sdk.sha256,
                        "packageName": format!("commandline-tools-linux-x64-{version}.zip")
                    }
                }
            }),
            json!({
                "platforms": {
                    "linux-x64": {
                        "downloadUrl": valid_url,
                        "sha256": "0".repeat(64),
                        "packageName": format!("commandline-tools-linux-x64-{version}.zip")
                    }
                }
            }),
        ] {
            assert!(validate_sdk_metadata(&serde_json::to_vec(&bad)?, &sdk).is_err());
        }

        let base = repo_root().join(".tmp");
        fs::create_dir_all(&base)?;
        let tmp = tempfile::tempdir_in(base)?;
        let nested = tmp.path().join("command-line-tools/bin");
        fs::create_dir_all(&nested)?;
        fs::write(nested.join("hvigorw"), b"#!/bin/sh")?;
        assert_eq!(
            find_hvigor_tools_root(tmp.path())?,
            tmp.path().join("command-line-tools")
        );
        Ok(())
    }
}
