use anyhow::{Context, Result, ensure};
use serde_json::Value;
use std::{
    env, fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
};

pub fn repository(repo: &str) -> Result<()> {
    ensure!(
        repo.split('/').count() == 2
            && repo.split('/').all(|p| !matches!(p, "" | "." | "..")
                && p.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-._".contains(&b))),
        "Expected owner/repository"
    );
    Ok(())
}

// curl never receives the bearer in argv, and authenticated metadata requests never follow redirects.
pub fn api(repo: &str, route: &str, public: bool) -> Result<Value> {
    repository(repo)?;
    let mut cmd = Command::new("curl");
    cmd.args([
        "-q",
        "-fsS",
        "--proto",
        "=https",
        "--max-time",
        if public { "30" } else { "60" },
        "-H",
        "Accept: application/vnd.github+json",
        "-H",
        "X-GitHub-Api-Version: 2022-11-28",
        "-A",
        "codex-mobile-bridge-download-stats",
        "-H",
        "@-",
    ]);
    let token = env::var("GH_TOKEN").unwrap_or_default();
    ensure!(public || !token.is_empty(), "Missing GH_TOKEN");
    ensure!(
        !token.contains(['\r', '\n']),
        "Invalid authorization header"
    );
    let mut child = cmd
        .arg(format!("https://api.github.com/repos/{repo}{route}"))
        .env_remove("GH_TOKEN")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    let mut input = child.stdin.take().context("Missing stdin")?;
    if !token.is_empty() {
        writeln!(input, "Authorization: Bearer {token}")?;
    }
    drop(input);
    let out = child.wait_with_output()?;
    ensure!(out.status.success(), "GitHub API request failed");
    Ok(serde_json::from_slice(&out.stdout)?)
}
pub fn rows(v: &Value) -> Result<&Vec<Value>> {
    v.as_array().context("Expected a GitHub list response")
}
pub fn write_json(file: &Path, v: &Value) -> Result<()> {
    fs::write(file, format!("{v:#}\n"))?;
    Ok(())
}
