use super::package::regular;
use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use std::{
    fs, io,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

pub fn digest(path: &Path) -> Result<String> {
    regular(path, false)?;
    let mut hash = Sha256::new();
    io::copy(&mut fs::File::open(path)?, &mut hash)?;
    Ok(hex::encode(hash.finalize()))
}

pub fn single(dir: &Path, suffix: &str, directory: bool) -> Result<PathBuf> {
    regular(dir, true)?;
    let mut found = None;
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        if path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.ends_with(suffix))
        {
            regular(&path, directory)?;
            ensure!(found.is_none(), "Multiple {suffix} entries");
            found = Some(path);
        }
    }
    found.with_context(|| format!("Missing {suffix} in {}", dir.display()))
}

pub fn timed(command: &mut Command, seconds: u64) -> Result<()> {
    let mut child = command.stdin(Stdio::null()).spawn()?;
    let start = Instant::now();
    loop {
        if let Some(status) = child.try_wait()? {
            ensure!(
                status.success(),
                "{:?} exited with {status}",
                command.get_program()
            );
            return Ok(());
        }
        if start.elapsed() >= Duration::from_secs(seconds) {
            let _ = child.kill();
            child.wait()?;
            anyhow::bail!("{:?} timed out", command.get_program());
        }
        thread::sleep(Duration::from_millis(100));
    }
}
