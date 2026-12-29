#[path = "release_guard/github.rs"]
mod github;
#[path = "release_guard/source.rs"]
mod source;
use anyhow::{Context, Result, bail, ensure};
use github::{rows, write_json};
use serde_json::{Value, json};
use source::{DESKTOP, VERSION, WINDOWS, changes, digest, git, sha};
use std::{
    collections::BTreeMap,
    env,
    fs::{self, OpenOptions},
    io::Write,
    path::Path,
    process::Command,
};
const BASE: &str = "ae665c0718755ae1fae297682079445f13f6fbf3";
const BASELINES: [(&str, &str, bool); 13] = [
    ("2.2.1", "old", false),
    ("2.2.2-preview.1", "preview1", true),
    ("2.2.2-preview.2", "preview2", true),
    ("2.2.2-preview.3", "preview3", true),
    ("2.2.2-preview.4", "preview4", true),
    ("2.2.3", "previous-stable", false),
    ("2.2.3-preview.3", "previous-preview", true),
    ("2.2.3-preview.4", "current-preview", true),
    ("2.2.4-preview.1", "preview-224-1", true),
    ("2.2.4-preview.2", "preview-224-2", true),
    ("2.2.4-preview.3", "preview-224-3", true),
    ("2.2.4-preview.4", "preview-224-4", true),
    ("2.2.4-preview.5", "preview-224-5", true),
];
const MATRIX: [(&str, &str, &str, &str); 5] = [
    (
        "macos-15",
        "arm64",
        "desktop-macOS-arm64",
        "macOS-arm64.zip",
    ),
    (
        "macos-15-intel",
        "x64",
        "desktop-macOS-x64",
        "macOS-x64.zip",
    ),
    (
        "windows-latest",
        "x64",
        "desktop-Windows-x64",
        "Windows-x64-Setup.exe",
    ),
    (
        "ubuntu-22.04",
        "x64",
        "desktop-Linux-x64",
        "Linux-amd64.deb",
    ),
    (
        "ubuntu-22.04-arm",
        "arm64",
        "desktop-Linux-arm64",
        "Linux-arm64.deb",
    ),
];
fn matrix(target: &str) -> Result<Value> {
    let mut list = vec![];
    for (os, arch, artifact, suffix) in MATRIX {
        if match target {
            "all" => true,
            "Windows" => os == "windows-latest",
            "remaining" => matches!(os, "windows-latest" | "macos-15"),
            "hosted-without-mac-arm" => os != "macos-15",
            _ => bail!("Unsupported acceptance platform"),
        } {
            list.push(json!({"os":os,"arch":arch,"artifact":artifact,"suffix":suffix}));
        }
    }
    Ok(json!({"include":list}))
}
fn version(product: &Value) -> Result<()> {
    ensure!(
        product["version"] == VERSION,
        "Unexpected frozen product version"
    );
    Ok(())
}
fn intel(source: &str, checkout: &str, product: &Value) -> Result<()> {
    ensure!(sha(source, 40), "Expected 40-character release source SHA");
    ensure!(source == checkout, "Intel checkout mismatch");
    version(product)
}
fn candidate(
    run: &Value,
    native: bool,
    hosted_windows_source_only: bool,
    fetch: impl FnOnce() -> Result<Value>,
) -> Result<()> {
    ensure!(
        run["path"] == DESKTOP
            && run["status"] == "completed"
            && (native || run["conclusion"] == "success"),
        "Candidate must be a successful Desktop builds run"
    );
    if native {
        ensure!(
            hosted_windows_source_only,
            "Platform-only verification is limited to hosted Windows native acceptance"
        );
        let jobs = fetch()?;
        let mut win = rows(&jobs["jobs"])?.iter().filter(|j| j["name"] == WINDOWS);
        ensure!(
            win.next()
                .is_some_and(|j| j["status"] == "completed" && j["conclusion"] == "success")
                && win.next().is_none(),
            "Expected one successful Windows package job"
        );
    }
    Ok(())
}
fn filenames(v: &str, suffix: &str) -> Vec<String> {
    let mut names = vec![
        "SHA256SUMS.txt".to_string(),
        "bridge-update.json".to_string(),
        format!("Codex-Mobile-Bridge-{v}-{suffix}"),
    ];
    if suffix == "Windows-x64-Setup.exe"
        && matches!(
            v,
            "2.2.1"
                | "2.2.2-preview.4"
                | "2.2.3"
                | "2.2.3-preview.3"
                | "2.2.3-preview.4"
                | "2.2.4-preview.1"
                | "2.2.4-preview.2"
                | "2.2.4-preview.3"
                | "2.2.4-preview.4"
                | "2.2.4-preview.5"
        )
    {
        names.push(format!("Codex-Mobile-Bridge-{v}-Windows-x64.zip"))
    }
    names
}
fn baselines(
    work: &Path,
    repo: &str,
    suffix: &str,
    mut api: impl FnMut(&str) -> Result<Value>,
    mut download: impl FnMut(&str, &Path) -> Result<()>,
) -> Result<Vec<Value>> {
    ensure!(
        MATRIX.iter().any(|row| row.3 == suffix),
        "Unknown baseline suffix"
    );
    let mut results = vec![];
    for (v, folder, preview) in BASELINES {
        let release = api(&format!("/releases/tags/v{v}"))?;
        ensure!(
            release["draft"] == false && release["prerelease"] == preview,
            "Expected official baseline release v{v}"
        );
        let dir = work.join(folder);
        fs::create_dir_all(&dir)?;
        let names = filenames(v, suffix);
        for file in &names {
            let url = format!("https://github.com/{repo}/releases/download/v{v}/{file}");
            let mut matches = rows(&release["assets"])?
                .iter()
                .filter(|a| a["name"] == file.as_str());
            ensure!(
                matches
                    .next()
                    .is_some_and(|a| a["browser_download_url"] == url)
                    && matches.next().is_none(),
                "Unexpected official release asset URL or duplicate: {file}"
            );
            download(&url, &dir.join(file))?;
        }
        let sums = fs::read_to_string(dir.join(&names[0]))?;
        let mut expected = BTreeMap::new();
        for line in sums.lines() {
            let (hash, file) = line
                .split_once(char::is_whitespace)
                .context("Malformed baseline checksum")?;
            ensure!(
                expected
                    .insert(file.trim_start().trim_start_matches('*'), hash)
                    .is_none(),
                "Ambiguous checksum"
            );
        }
        let mut hashes = BTreeMap::new();
        for file in &names[1..] {
            let actual = digest(&dir.join(file))?;
            ensure!(
                expected.get(file.as_str()) == Some(&actual.as_str()),
                "Official baseline checksum mismatch: {file}"
            );
            hashes.insert(file, actual);
        }
        write_json(&dir.join("release.json"), &release)?;
        results.push(json!({"version":v,"release":release["html_url"],"sha256":hashes}));
    }
    Ok(results)
}
fn download(url: &str, file: &Path) -> Result<()> {
    let out = OpenOptions::new().write(true).create_new(true).open(file)?;
    let status = Command::new("curl")
        .args([
            "-q",
            "-fsSL",
            "--proto",
            "=https",
            "--proto-redir",
            "=https",
            url,
        ])
        .env_remove("GH_TOKEN")
        .stdout(out)
        .status()?;
    ensure!(status.success(), "Official asset download failed");
    Ok(())
}
fn guard(source: &str, mut git_call: impl FnMut(&[&str]) -> Result<String>) -> Result<()> {
    ensure!(
        sha(source, 40),
        "Product source must be an exact 40-character commit SHA"
    );
    git_call(&["merge-base", "--is-ancestor", BASE, source])?;
    version(&serde_json::from_str(&git_call(&[
        "show",
        &format!("{source}:package.json"),
    ])?)?)
}
fn flag(name: &str) -> bool {
    env::var(name).as_deref() == Ok("true")
}
fn main() -> Result<()> {
    let args = env::args().skip(1).collect::<Vec<_>>();
    match args.as_slice() {
        [mode] if mode == "matrix" => {
            let m = matrix(&env::var("TARGET_OS")?)?;
            writeln!(
                OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(env::var("GITHUB_OUTPUT")?)?,
                "matrix={m}"
            )?;
            return Ok(());
        }
        [mode, from, to] if matches!(mode.as_str(), "diff" | "preview-diff") => {
            changes(from, to, mode == "preview-diff")?;
            return Ok(());
        }
        [mode] if mode == "intel" => {
            return intel(
                &env::var("SOURCE_REF")?,
                git(&["rev-parse", "HEAD"])?.trim(),
                &serde_json::from_slice(&fs::read("package.json")?)?,
            );
        }
        [] => {}
        _ => bail!("Unknown acceptance command"),
    }
    let source = env::var("SOURCE_REF")?;
    guard(&source, git)?;
    let repo = env::var("GITHUB_REPOSITORY")?;
    let api = |route: &str| github::api(&repo, route, false);
    let id = env::var("CANDIDATE_RUN_ID")?.parse::<u64>()?;
    let run = api(&format!("/actions/runs/{id}"))?;
    let build = run["head_sha"].as_str().context("Missing build source")?;
    ensure!(sha(build, 40), "Invalid build source");
    let build_changes = if source == build {
        vec![]
    } else {
        changes(&source, build, false)?
    };
    let native = flag("WINDOWS_NATIVE_ONLY");
    let source_only = flag("SOURCE_ONLY");
    candidate(
        &run,
        native,
        source_only
            && cfg!(windows)
            && flag("GITHUB_ACTIONS")
            && env::var("RUNNER_ENVIRONMENT").as_deref() == Ok("github-hosted"),
        || api(&format!("/actions/runs/{id}/jobs?per_page=100")),
    )?;
    let changed = changes(&source, "HEAD", false)?;
    if source_only {
        println!(
            "{}",
            if native {
                "Verified successful Windows package and acceptance-only checkout"
            } else {
                "Verified exact candidate build and acceptance-only checkout before signing"
            }
        );
        return Ok(());
    }
    let work = Path::new(".tmp/published-upgrade");
    let verified = baselines(work, &repo, &env::var("OLD_ASSET_SUFFIX")?, api, download)?;
    write_json(
        &work.join("provenance.json"),
        &json!({"source":source,"candidateRun":run["html_url"],"buildSource":build,"sourceEquivalentChanges":build_changes,"baselines":verified,"acceptanceOnlyChanges":changed,"mode":"original-preview3-preview4-224p1-224p2-224p3-224p4-224p5-and-stable-updaters-to-ci-candidate-on-macos-windows; older-baselines-manual; updater-return-previous-stable","candidateManifest":"same-run CI signature using original shipped public key; no release publication","catalogue":"fixture release directory; original official baseline manifests/packages and signed CI candidate"}),
    )?;
    println!(
        "Verified official stable and preview packages through 2.2.4-preview.5 and exact candidate build provenance"
    );
    Ok(())
}
#[cfg(test)]
#[path = "release_guard/acceptance_tests.rs"]
mod tests;
