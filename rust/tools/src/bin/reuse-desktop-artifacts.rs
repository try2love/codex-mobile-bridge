#[path = "release_guard/github.rs"]
mod github;
#[path = "release_guard/source.rs"]
mod source;
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use source::{DESKTOP, VERSION, WINDOWS, changes, digest, git, sha};
use std::{
    collections::{BTreeMap, BTreeSet},
    env,
    fs::{self, File},
    path::Path,
    process::Command,
};
const PLATFORMS: [(&str, &str, [&str; 2]); 5] = [
    (
        "desktop-Windows-x64",
        WINDOWS,
        ["Windows-x64-Setup.exe", "Windows-x64.zip"],
    ),
    (
        "desktop-macOS-arm64",
        "package (macos-26, arm64, mac-arm64)",
        ["macOS-arm64.dmg", "macOS-arm64.zip"],
    ),
    (
        "desktop-macOS-x64",
        "package (macos-15-intel, x64, mac)",
        ["macOS-x64.dmg", "macOS-x64.zip"],
    ),
    (
        "desktop-Linux-x64",
        "linux (ubuntu-22.04, x64, amd64, x86_64)",
        ["Linux-amd64.deb", "Linux-x86_64.AppImage"],
    ),
    (
        "desktop-Linux-arm64",
        "linux (ubuntu-22.04-arm, arm64, arm64, arm64)",
        ["Linux-arm64.deb", "Linux-arm64.AppImage"],
    ),
];
const VNT: &str = "bridge-vnt-source.tar.gz";
fn select<'a>(run: &Value, source: &str, assets: &'a [Value], name: &str) -> Result<&'a Value> {
    let mut found = assets.iter().filter(|a| a["name"] == name);
    let a = found.next().context("Missing upstream artifact")?;
    ensure!(found.next().is_none(), "Duplicate artifact");
    ensure!(
        a["expired"] == false
            && a["size_in_bytes"].as_u64().unwrap_or_default() > 0
            && a["workflow_run"]["head_sha"] == source
            && run["id"].is_u64()
            && a["workflow_run"]["id"] == run["id"]
            && a["digest"]
                .as_str()
                .and_then(|s| s.strip_prefix("sha256:"))
                .is_some_and(|s| sha(s, 64)),
        "Invalid or expired upstream artifact"
    );
    Ok(a)
}
fn validate<'a>(
    run: &Value,
    source: &str,
    jobs: &'a [Value],
    assets: &'a [Value],
    index: usize,
    changed: &[String],
) -> Result<(&'a Value, &'a Value)> {
    ensure!(
        sha(source, 40)
            && run["head_sha"] == source
            && run["path"] == DESKTOP
            && run["status"] == "completed",
        "Unexpected upstream Desktop builds run"
    );
    source::allowed(changed, false)?;
    let (name, label, _) = PLATFORMS[index];
    let mut latest = None;
    for job in jobs.iter().filter(|j| {
        j["name"] == label || (index == 1 && j["name"] == "package (macos-15, arm64, mac-arm64)")
    }) {
        let id = job["id"].as_u64().context("Missing job id")?;
        if latest.is_none_or(|(other, _)| id > other) {
            latest = Some((id, job));
        }
    }
    let (_, job) = latest.context("Missing original package job")?;
    ensure!(
        job["status"] == "completed" && job["conclusion"] == "success" && job["head_sha"] == source,
        "Upstream platform job did not succeed"
    );
    Ok((select(run, source, assets, name)?, job))
}
fn pick(
    index: usize,
    default: (String, String),
    get: impl Fn(&str) -> String,
) -> Result<(String, String)> {
    let mut selection = default;
    for (i, prefix) in ["WINDOWS", "MAC_ARM", "MAC_INTEL"].iter().enumerate() {
        let run = get(&format!("REUSE_{prefix}_RUN_ID"));
        let source = get(&format!("REUSE_{prefix}_SOURCE_REF"));
        ensure!(
            run.is_empty() == source.is_empty() && (run.is_empty() || sha(&source, 40)),
            "Incomplete or invalid {prefix} override"
        );
        if !run.is_empty() && i == index {
            selection = (run, source);
        }
    }
    Ok(selection)
}
fn pages(route: &str, field: &str, api: impl Fn(&str) -> Result<Value>) -> Result<Vec<Value>> {
    let mut all = vec![];
    let sep = if route.contains('?') { '&' } else { '?' };
    for page in 1..=100 {
        let data = api(&format!("{route}{sep}per_page=100&page={page}"))?;
        let rows = github::rows(&data[field])?;
        all.extend_from_slice(rows);
        if rows.len() < 100 {
            return Ok(all);
        }
    }
    bail!("Unexpected API pagination overflow")
}
fn download(repo: &str, a: &Value, file: &Path) -> Result<()> {
    let id = a["id"].as_u64().context("Invalid artifact id")?;
    let status = Command::new("gh")
        .args([
            "api",
            "--hostname",
            "github.com",
            &format!("repos/{repo}/actions/artifacts/{id}/zip"),
        ])
        .stdout(File::create_new(file)?)
        .status()?;
    ensure!(status.success(), "Upstream artifact download failed");
    Ok(())
}
// Read only exact, reviewed filenames to stdout; never let an archive choose a destination or create a symlink.
fn reader(archive: &Path, member: Option<&str>) -> Command {
    let mut cmd = if cfg!(windows) {
        let mut c = Command::new("tar");
        c.arg(if member.is_some() { "-xOf" } else { "-tf" });
        c
    } else {
        let mut c = Command::new("unzip");
        c.arg(if member.is_some() { "-p" } else { "-Z1" });
        c
    };
    cmd.arg(archive);
    if let Some(name) = member {
        if cfg!(windows) {
            cmd.arg("--").arg(name);
        } else {
            cmd.arg(name);
        }
    }
    cmd
}
fn extract(
    archive: &Path,
    a: &Value,
    root: &Path,
    platform: Option<usize>,
) -> Result<BTreeMap<String, String>> {
    ensure!(
        a["digest"] == format!("sha256:{}", digest(archive)?),
        "Upstream artifact archive digest mismatch"
    );
    let mut magic = [0; 4];
    std::io::Read::read_exact(&mut File::open(archive)?, &mut magic)?;
    ensure!(&magic == b"PK\x03\x04", "Expected ZIP");
    let listing = reader(archive, None).output()?;
    ensure!(listing.status.success(), "Invalid ZIP");
    let text = String::from_utf8(listing.stdout)?;
    let names = text.lines().map(str::to_owned).collect::<BTreeSet<_>>();
    ensure!(names.len() == text.lines().count(), "Duplicate ZIP member");
    let mut outputs = vec![];
    let mut hashes = BTreeMap::new();
    if let Some(i) = platform {
        let expected = PLATFORMS[i]
            .2
            .map(|s| format!("Codex-Mobile-Bridge-{VERSION}-{s}"));
        let nested = names.contains(&format!("vnt/{VNT}"));
        for file in expected {
            outputs.push((
                if nested {
                    format!("desktop/{file}")
                } else {
                    file.clone()
                },
                root.join("packages").join(file),
            ));
        }
        if nested {
            outputs.push((format!("vnt/{VNT}"), root.join("vnt").join(VNT)));
        }
    } else {
        outputs.push((VNT.to_owned(), root.join("vnt").join(VNT)));
    }
    ensure!(
        names == outputs.iter().map(|(name, _)| name.clone()).collect(),
        "Incomplete upstream artifact"
    );
    if platform.is_some() {
        fs::create_dir(root.join("packages"))?;
    }
    for (name, target) in outputs {
        if target.ends_with(VNT) {
            fs::create_dir(root.join("vnt"))?;
        }
        let status = reader(archive, Some(&name))
            .stdout(File::create_new(&target)?)
            .status()?;
        ensure!(status.success(), "Invalid compressed member");
        if !target.ends_with(VNT) {
            hashes.insert(
                target.file_name().unwrap().to_string_lossy().into_owned(),
                digest(&target)?,
            );
        }
    }
    Ok(hashes)
}
fn main() -> Result<()> {
    let name = env::var("REUSE_ARTIFACT")?;
    let i = PLATFORMS
        .iter()
        .position(|row| row.0 == name)
        .context("Unsupported platform")?;
    let (id, source) = pick(
        i,
        (env::var("REUSE_RUN_ID")?, env::var("REUSE_SOURCE_REF")?),
        |k| env::var(k).unwrap_or_default(),
    )?;
    let checkout = env::var("SOURCE_REF")?;
    ensure!(
        sha(&checkout, 40) && sha(&source, 40) && git(&["rev-parse", "HEAD"])?.trim() == checkout,
        "Invalid build checkout or source"
    );
    let id = id.parse::<u64>()?;
    let changed = changes(&source, &checkout, false)?;
    let repo = env::var("GITHUB_REPOSITORY")?;
    let api = |route: &str| github::api(&repo, route, false);
    let route = format!("/actions/runs/{id}");
    let run = api(&route)?;
    ensure!(run["id"] == id, "Unexpected run id");
    let assets = pages(&format!("{route}/artifacts"), "artifacts", api)?;
    let jobs = pages(&format!("{route}/jobs?filter=all"), "jobs", api)?;
    let (a, job) = validate(&run, &source, &jobs, &assets, i, &changed)?;
    let parent = Path::new(".tmp/desktop-reuse");
    fs::create_dir_all(parent)?;
    let root = parent.join(&name);
    fs::create_dir(&root)?;
    let archive = root.join("artifact.zip");
    download(&repo, a, &archive)?;
    let hashes = extract(&archive, a, &root, Some(i))?;
    let corresponding = root.join("vnt").join(VNT);
    let mut separate = None;
    if !corresponding.is_file() {
        let src = select(
            &run,
            &source,
            &assets,
            &name.replacen("desktop-", "vnt-source-", 1),
        )?;
        let file = root.join("source.zip");
        download(&repo, src, &file)?;
        extract(&file, src, &root, None)?;
        separate = Some(src);
    }
    github::write_json(
        &root.join("provenance.json"),
        &json!({"productSource":source,"buildSource":checkout,"upstreamRun":run["html_url"],"upstreamJob":job["id"],"artifact":a,"sourceEquivalentChanges":changed,"packages":hashes,"correspondingSource":{"sha256":digest(&corresponding)?,"artifact":separate}}),
    )
}
#[cfg(test)]
#[path = "release_guard/reuse_tests.rs"]
mod tests;
