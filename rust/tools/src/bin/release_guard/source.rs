use anyhow::{Result, ensure};
use sha2::{Digest, Sha256};
use std::{fs::File, path::Path, process::Command};
pub const VERSION: &str = "2.2.4-preview.4";
pub const DESKTOP: &str = ".github/workflows/desktop.yml";
pub const WINDOWS: &str = "package (windows-latest, x64)";
pub fn sha(s: &str, n: usize) -> bool {
    s.len() == n
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
pub fn git(args: &[&str]) -> Result<String> {
    let out = Command::new("git").args(args).output()?;
    ensure!(out.status.success(), "git {} failed", args[0]);
    Ok(String::from_utf8(out.stdout)?)
}
pub fn allowed(paths: &[String], preview: bool) -> Result<()> {
    let whitelist = include_str!("acceptance-files.txt");
    for p in paths {
        ensure!(
            (preview && p == "RELEASE_NOTES.md") || whitelist.lines().any(|line| line == p),
            "Unexpected product difference: {p}"
        );
    }
    Ok(())
}
pub fn changes(from: &str, to: &str, preview: bool) -> Result<Vec<String>> {
    ensure!(
        sha(from, 40) && (to == "HEAD" || sha(to, 40)),
        "Expected immutable commits"
    );
    // Inspect both sides of a rename; never treat a destination on the list as permission to delete a product file.
    let paths = git(&["diff", "--no-renames", "--name-only", "-z", from, to, "--"])?
        .split_terminator('\0')
        .map(str::to_string)
        .collect::<Vec<_>>();
    allowed(&paths, preview)?;
    Ok(paths)
}
pub fn digest(file: &Path) -> Result<String> {
    let mut hash = Sha256::new();
    std::io::copy(&mut File::open(file)?, &mut hash)?;
    Ok(hex::encode(hash.finalize()))
}
