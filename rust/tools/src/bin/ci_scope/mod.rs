use anyhow::{Context, Result, bail, ensure};
use std::{
    fs::OpenOptions,
    io::Write,
    path::{Path, PathBuf},
    process::Command,
};

pub fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn is_exact_sha(value: &str) -> bool {
    value.len() == 40 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn is_zero_sha(value: &str) -> bool {
    is_exact_sha(value) && value.bytes().all(|byte| byte == b'0')
}

pub fn changed_paths(root: &Path, base: Option<&str>, head: &str) -> Result<Vec<String>> {
    if !is_exact_sha(head) {
        bail!("Expected an exact head commit");
    }
    let base = base.unwrap_or("");
    let output = if !is_exact_sha(base) || is_zero_sha(base) {
        Command::new("git")
            .args(["ls-tree", "-r", "--name-only", "-z", head])
            .current_dir(root)
            .output()
            .context("failed to run git ls-tree")?
    } else {
        Command::new("git")
            .args(["diff", "--no-renames", "--name-only", "-z", base, head])
            .current_dir(root)
            .output()
            .context("failed to run git diff")?
    };
    ensure!(
        output.status.success(),
        "git command failed with {}: {}",
        output.status,
        String::from_utf8_lossy(&output.stderr).trim()
    );
    let stdout = String::from_utf8(output.stdout).context("git output is not valid UTF-8")?;
    Ok(stdout
        .split('\0')
        .filter(|path| !path.is_empty())
        .map(str::to_owned)
        .collect())
}

pub fn append_utf8(path: &Path, content: &str) -> Result<()> {
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .with_context(|| format!("cannot open {}", path.display()))?;
    file.write_all(content.as_bytes())
        .with_context(|| format!("cannot write {}", path.display()))?;
    Ok(())
}
