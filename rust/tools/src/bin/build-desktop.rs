//! Rust desktop packaging metadata, resource validation, and workflow source guards.
#[path = "../desktop_package/mod.rs"]
mod package;
use anyhow::{Context, Result, bail, ensure};
use package::{regular, root};
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    env, fs,
    path::{Component, Path, PathBuf},
    process::Command,
};

pub const DATA_FORMAT: &str = "bridge-data-v1";
const INTEL_REUSE_SHA: &str = "ad5e929dbade70ec1bb8429abb99f6a9a6477e7f";
const INTEL_REUSE_RUN: &str = "44759627600";
const INTEL_REUSE_ALLOWED: [&str; 3] = [
    ".github/workflows/desktop.yml",
    "scripts/smoke-update-controller.cjs",
    "tests/release-assets.test.cjs",
];

fn valid_sha(value: &str) -> bool {
    value.len() == 40
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn normalized_platform(os: &str) -> Result<&'static str> {
    match os {
        "macos" | "darwin" => Ok("darwin"),
        "windows" | "win32" => Ok("win32"),
        "linux" => Ok("linux"),
        _ => bail!("Unsupported desktop packaging platform: {os}"),
    }
}

fn normalized_arch(arch: &str) -> Result<&'static str> {
    match arch {
        "aarch64" | "arm64" => Ok("arm64"),
        "x86_64" | "AMD64" | "x64" => Ok("x64"),
        _ => bail!("Unsupported desktop packaging architecture: {arch}"),
    }
}

fn validate_relative_resource(repo_root: &Path, relative: &str) -> Result<PathBuf> {
    let rel = Path::new(relative);
    ensure!(
        !rel.as_os_str().is_empty()
            && !rel.is_absolute()
            && rel
                .components()
                .all(|component| matches!(component, Component::Normal(_))),
        "Invalid gateway resource path: {relative}"
    );
    let full = repo_root.join(rel);
    regular(&full, false)?;
    ensure!(
        fs::metadata(&full)?.len() > 0,
        "Gateway resource must not be empty: {relative}"
    );
    Ok(full)
}

fn validate_gateway_manifest(repo_root: &Path) -> Result<Vec<String>> {
    let manifest_path = repo_root.join("scripts/gateway-resources.json");
    regular(&manifest_path, false)?;
    let entries: Vec<String> = serde_json::from_slice(&fs::read(&manifest_path)?)
        .context("Invalid scripts/gateway-resources.json")?;
    ensure!(!entries.is_empty(), "Gateway resource manifest is empty");
    for entry in &entries {
        validate_relative_resource(repo_root, entry)?;
    }
    Ok(entries)
}

fn build_update_version(repo_root: &Path, os: &str, arch: &str) -> Result<Value> {
    let package_path = repo_root.join("package.json");
    regular(&package_path, false)?;
    let package_json: Value =
        serde_json::from_slice(&fs::read(package_path)?).context("Invalid package.json")?;
    let version = package_json["version"]
        .as_str()
        .filter(|value| !value.is_empty())
        .context("Missing version in package.json")?;
    Ok(json!({
        "version": version,
        "dataFormat": DATA_FORMAT,
        "platform": normalized_platform(os)?,
        "arch": normalized_arch(arch)?,
    }))
}

fn write_update_version(repo_root: &Path, os: &str, arch: &str) -> Result<PathBuf> {
    let metadata = build_update_version(repo_root, os, arch)?;
    let dist = repo_root.join("dist");
    fs::create_dir_all(&dist)?;
    regular(&dist, true)?;
    let output = dist.join("update-version.json");
    fs::write(&output, serde_json::to_vec(&metadata)?)?;
    Ok(output)
}

fn run_bridge_tool(repo_root: &Path, bin: &str) -> Result<()> {
    let status = Command::new("cargo")
        .args([
            "run",
            "--locked",
            "--quiet",
            "-p",
            "bridge-tools",
            "--bin",
            bin,
        ])
        .current_dir(repo_root)
        .status()
        .with_context(|| format!("Failed to invoke bridge-tools binary {bin}"))?;
    ensure!(
        status.success(),
        "bridge-tools binary {bin} failed with {status}"
    );
    Ok(())
}

fn prepare_native(repo_root: &Path) -> Result<()> {
    validate_gateway_manifest(repo_root)?;
    for tool in ["build-client-helpers", "build-vnt", "bundle-cloudflared"] {
        run_bridge_tool(repo_root, tool)?;
    }
    if cfg!(windows) {
        run_bridge_tool(repo_root, "bundle-conpty")?;
    }
    Ok(())
}

fn git_output(repo_root: &Path, args: &[&str]) -> Result<String> {
    let output = Command::new("git")
        .args(args)
        .current_dir(repo_root)
        .output()
        .with_context(|| format!("Failed to run git {}", args.join(" ")))?;
    ensure!(
        output.status.success(),
        "git {} failed: {}",
        args.join(" "),
        String::from_utf8_lossy(&output.stderr).trim()
    );
    Ok(String::from_utf8(output.stdout)?.trim().to_owned())
}

fn verify_ancestor(repo_root: &Path, source: &str) -> Result<()> {
    ensure!(valid_sha(source), "Exact source SHA required");
    let status = Command::new("git")
        .args(["merge-base", "--is-ancestor", source, "HEAD"])
        .current_dir(repo_root)
        .status()?;
    ensure!(
        status.success(),
        "Source {source} is not an ancestor of HEAD"
    );
    Ok(())
}

fn verify_exact_head(head: &str, source: &str) -> Result<()> {
    ensure!(valid_sha(source), "Exact build SHA required");
    ensure!(head == source, "Build checkout mismatch");
    Ok(())
}

fn validate_intel_reuse_run(run: &Value, changed_files: &BTreeSet<String>) -> Result<()> {
    ensure!(
        run["head_sha"].as_str() == Some(INTEL_REUSE_SHA)
            && run["conclusion"].as_str() == Some("success"),
        "Completed Intel baseline run mismatch"
    );
    let allowed: BTreeSet<&str> = INTEL_REUSE_ALLOWED.into_iter().collect();
    let unexpected: Vec<&str> = changed_files
        .iter()
        .map(String::as_str)
        .filter(|path| !allowed.contains(path))
        .collect();
    ensure!(
        unexpected.is_empty(),
        "Unexpected Intel packaging diff: {}",
        unexpected.join(", ")
    );
    Ok(())
}

fn verify_intel_reuse(repo_root: &Path) -> Result<()> {
    let endpoint = format!("repos/try2love/codex-mobile-bridge/actions/runs/{INTEL_REUSE_RUN}");
    let response = Command::new("gh")
        .args(["api", &endpoint])
        .current_dir(repo_root)
        .output()
        .context("Failed to query upstream Intel release run with gh")?;
    ensure!(
        response.status.success(),
        "gh api failed: {}",
        String::from_utf8_lossy(&response.stderr).trim()
    );
    let run: Value = serde_json::from_slice(&response.stdout)?;
    let fetch = Command::new("git")
        .args(["fetch", "--no-tags", "--depth=1", "origin", INTEL_REUSE_SHA])
        .current_dir(repo_root)
        .status()?;
    ensure!(fetch.success(), "git fetch origin {INTEL_REUSE_SHA} failed");
    let diff = git_output(repo_root, &["diff", "--name-only", INTEL_REUSE_SHA, "HEAD"])?;
    let changed: BTreeSet<String> = diff
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect();
    validate_intel_reuse_run(&run, &changed)
}

fn main() -> Result<()> {
    let repo_root = root();
    let args: Vec<String> = env::args().skip(1).collect();
    match args.as_slice() {
        [cmd] if cmd == "prepare-native" => prepare_native(&repo_root),
        [cmd] if cmd == "write-update-version" => {
            validate_gateway_manifest(&repo_root)?;
            let out = write_update_version(&repo_root, env::consts::OS, env::consts::ARCH)?;
            println!("Wrote {}", out.display());
            Ok(())
        }
        [cmd, flag, target_root] if cmd == "write-update-version" && flag == "--root" => {
            let out =
                write_update_version(Path::new(target_root), env::consts::OS, env::consts::ARCH)?;
            println!("Wrote {}", out.display());
            Ok(())
        }
        [cmd, mode, source] if cmd == "verify-source" && mode == "ancestor" => {
            verify_ancestor(&repo_root, source)
        }
        [cmd, mode, source] if cmd == "verify-source" && mode == "exact" => {
            let head = git_output(&repo_root, &["rev-parse", "HEAD"])?;
            verify_exact_head(&head, source)
        }
        [cmd, mode] if cmd == "verify-source" && mode == "intel-reuse" => {
            verify_intel_reuse(&repo_root)
        }
        [] => bail!(
            "Rust/Tauri candidate packages are built via package-rust-windows.ps1, package-rust-macos.sh, and package-rust-linux.sh (unsigned candidates; never promoted to signed release installers). Use `build-desktop prepare-native`, `build-desktop write-update-version`, or `build-desktop verify-source` for release metadata and provenance checks."
        ),
        _ => bail!(
            "Usage: build-desktop <prepare-native | write-update-version [--root DIR] | verify-source <ancestor SHA | exact SHA | intel-reuse>>"
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn update_version_declares_runtime_data_format_and_normalized_targets() -> Result<()> {
        let temp = tempfile::tempdir()?;
        fs::write(
            temp.path().join("package.json"),
            r#"{"version":"2.2.2-preview.3"}"#,
        )?;
        let mac = build_update_version(temp.path(), "macos", "aarch64")?;
        assert_eq!(mac["version"], "2.2.2-preview.3");
        assert_eq!(mac["dataFormat"], "bridge-data-v1");
        assert_eq!(mac["platform"], "darwin");
        assert_eq!(mac["arch"], "arm64");

        let win = build_update_version(temp.path(), "windows", "x86_64")?;
        assert_eq!(win["platform"], "win32");
        assert_eq!(win["arch"], "x64");

        let written = write_update_version(temp.path(), "linux", "x86_64")?;
        let parsed: Value = serde_json::from_slice(&fs::read(written)?)?;
        assert_eq!(parsed["platform"], "linux");
        assert_eq!(parsed["arch"], "x64");
        assert_eq!(parsed["dataFormat"], DATA_FORMAT);
        Ok(())
    }

    #[test]
    fn large_unicode_resource_list_roundtrips_json_without_command_line_truncation() -> Result<()> {
        let mut args = Vec::with_capacity(1001);
        let segment = format!("F:/中文 路径/资源/{}:bridge/resources", "x".repeat(200));
        for _ in 0..500 {
            args.push("--add-data".to_owned());
            args.push(segment.clone());
        }
        args.push("desktop.py".to_owned());
        let encoded = serde_json::to_string(&args)?;
        assert!(encoded.len() > 32767);
        let decoded: Vec<String> = serde_json::from_str(&encoded)?;
        assert_eq!(decoded, args);
        Ok(())
    }

    #[test]
    fn gateway_resource_validation_rejects_traversal_and_empty_files() -> Result<()> {
        let temp = tempfile::tempdir()?;
        fs::create_dir_all(temp.path().join("scripts"))?;
        fs::write(temp.path().join("scripts/ok.txt"), b"ok")?;
        fs::write(temp.path().join("scripts/empty.txt"), b"")?;
        assert!(validate_relative_resource(temp.path(), "scripts/ok.txt").is_ok());
        assert!(validate_relative_resource(temp.path(), "scripts/empty.txt").is_err());
        assert!(validate_relative_resource(temp.path(), "../outside.txt").is_err());
        assert!(validate_relative_resource(temp.path(), "/abs.txt").is_err());
        Ok(())
    }

    #[test]
    fn source_guards_enforce_exact_lowercase_shas_and_intel_whitelist() -> Result<()> {
        let sha = "a".repeat(40);
        verify_exact_head(&sha, &sha)?;
        assert!(verify_exact_head(&sha, &"A".repeat(40)).is_err());
        assert!(verify_exact_head(&sha, "short").is_err());
        assert!(verify_exact_head(&sha, &"b".repeat(40)).is_err());

        let valid_run = json!({
            "head_sha": INTEL_REUSE_SHA,
            "conclusion": "success",
        });
        let allowed_changes: BTreeSet<String> = [
            ".github/workflows/desktop.yml".to_owned(),
            "tests/release-assets.test.cjs".to_owned(),
        ]
        .into_iter()
        .collect();
        validate_intel_reuse_run(&valid_run, &allowed_changes)?;

        let forbidden_changes: BTreeSet<String> = ["rust/desktop/src/main.rs".to_owned()]
            .into_iter()
            .collect();
        assert!(validate_intel_reuse_run(&valid_run, &forbidden_changes).is_err());
        assert!(
            validate_intel_reuse_run(
                &json!({"head_sha": INTEL_REUSE_SHA, "conclusion": "failure"}),
                &allowed_changes
            )
            .is_err()
        );
        Ok(())
    }
}
