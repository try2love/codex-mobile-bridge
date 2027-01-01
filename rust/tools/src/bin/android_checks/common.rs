use anyhow::{Context, Result, ensure};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};
pub fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_owned()
}
pub fn run(c: &mut Command) -> Result<()> {
    let status = c.status().with_context(|| {
        format!(
            "cannot launch {:?}; required platform tools unavailable",
            c.get_program()
        )
    })?;
    ensure!(status.success(), "{:?} failed: {status}", c.get_program());
    Ok(())
}
pub fn first(base: &Path, suffix: &str) -> Result<PathBuf> {
    fs::read_dir(base)
        .with_context(|| format!("missing tools: {}", base.display()))?
        .filter_map(|p| p.ok())
        .map(|p| p.path().join(suffix))
        .find(|p| p.exists())
        .with_context(|| format!("missing {suffix} below {}", base.display()))
}
pub fn find_jdk(base: &Path) -> Result<PathBuf> {
    first(base, "Contents/Home").or_else(|_| {
        fs::read_dir(base)
            .with_context(|| format!("missing tools: {}", base.display()))?
            .filter_map(|p| p.ok())
            .map(|p| p.path())
            .find(|p| {
                ["javac", "javac.exe"]
                    .into_iter()
                    .any(|n| p.join("bin").join(n).is_file())
            })
            .with_context(|| format!("missing jdk below {}", base.display()))
    })
}
pub fn sdk_bin(dir: &Path, name: &str) -> PathBuf {
    for ext in ["", ".exe", ".bat", ".cmd"] {
        let p = dir.join(format!("{name}{ext}"));
        if p.is_file() {
            return p;
        }
    }
    dir.join(name)
}
