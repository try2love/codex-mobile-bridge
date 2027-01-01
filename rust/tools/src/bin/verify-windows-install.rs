//! Formal NSIS acceptance only. The candidate ZIP follows its own transaction tests.
#[path = "../desktop_package/mod.rs"]
mod package;
use anyhow::{Context, Result, ensure};
#[path = "../desktop_package/archive.rs"]
mod archive;
use archive::{digest, single, timed};
use package::{regular, root};
use std::{
    collections::BTreeMap,
    ffi::OsString,
    fs, io,
    path::{Path, PathBuf},
    process::Command,
    thread,
    time::{Duration, Instant},
};

type Payload = BTreeMap<PathBuf, String>;
fn snapshot(source: &Path) -> Result<Payload> {
    let mut entries = Payload::new();
    let mut pending = vec![source.to_owned()];
    while let Some(dir) = pending.pop() {
        regular(&dir, true)?;
        for item in fs::read_dir(&dir)? {
            let path = item?.path();
            if fs::symlink_metadata(&path)?.is_dir() {
                pending.push(path)
            } else {
                entries.insert(path.strip_prefix(source)?.to_owned(), digest(&path)?);
            }
        }
    }
    ensure!(!entries.is_empty(), "The unpacked payload is missing.");
    Ok(entries)
}

fn present(target: &Path, relative: &Path) -> Result<bool> {
    let mut path = target.to_owned();
    for component in relative
        .iter()
        .chain(std::iter::once(std::ffi::OsStr::new("")))
    {
        match fs::symlink_metadata(&path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(e) => return Err(e.into()),
            Ok(_) => regular(&path, !component.is_empty())?,
        }
        if !component.is_empty() {
            path.push(component);
        }
    }
    Ok(true)
}
fn compare(expected: &Payload, target: &Path, timeout: Duration) -> Result<()> {
    let started = Instant::now();
    loop {
        let mut missing = Vec::new();
        for path in expected.keys() {
            if !present(target, path)? {
                missing.push(path.display().to_string());
            }
        }
        if missing.is_empty() {
            break;
        }
        ensure!(
            started.elapsed() < timeout,
            "Installer omitted files: {}",
            missing.join(", ")
        );
        thread::sleep(Duration::from_secs(1));
    }
    let mut changed = Vec::new();
    for (path, hash) in expected {
        if digest(&target.join(path))? != *hash {
            changed.push(path.display().to_string());
        }
    }
    ensure!(
        changed.is_empty(),
        "Installed payload differs: {}",
        changed.join(", ")
    );
    Ok(())
}
fn destination(path: &Path) -> Result<OsString> {
    let path = std::path::absolute(path)?;
    ensure!(
        path.file_name().is_some()
            && !path
                .components()
                .any(|c| c == std::path::Component::ParentDir),
        "Expected an isolated directory"
    );
    ensure!(
        matches!(fs::symlink_metadata(&path),Err(e) if e.kind()==io::ErrorKind::NotFound),
        "Use a new isolated installation directory."
    );
    let parent = path.parent().context("Missing installation parent")?;
    for dir in parent.ancestors().collect::<Vec<_>>().into_iter().rev() {
        if !dir.try_exists()? {
            fs::create_dir(dir)?;
        }
        regular(dir, true)?;
    }
    let mut arg = OsString::from("/D=");
    arg.push(path);
    Ok(arg)
}
fn main() -> Result<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    ensure!(
        args.len() == 2 && args[0] == "--target" && !args[1].is_empty(),
        "Usage: verify-windows-install --target <new-directory>"
    );
    ensure!(
        cfg!(windows),
        "The installer check requires a Windows runner."
    );
    let dist = root().join("dist");
    regular(&dist, true)?;
    let desktop = dist.join("desktop");
    let installer = single(&desktop, "-Windows-x64-Setup.exe", false)?;
    let expected = snapshot(&desktop.join("win-unpacked"))?;
    let target = std::path::absolute(&args[1])?;
    let last = destination(&target)?;
    let mut command = Command::new(installer);
    command.arg("/S");
    // NSIS consumes the rest of the raw command line, even for a path with spaces.
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.raw_arg(last);
    }
    #[cfg(not(windows))]
    let _ = last;
    timed(&mut command, 180)?;
    compare(&expected, &target, Duration::from_secs(60))?;
    println!(
        "Verified complete installed payload: {} files at {}",
        expected.len(),
        target.display()
    );
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_missing_and_corrupted_payload() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let source = dir.path().join("src");
        let target = dir.path().join("隔离 安装");
        fs::create_dir_all(source.join("a"))?;
        assert!(snapshot(&source).is_err());
        fs::write(source.join("a/文件"), b"abc")?;
        let expected = snapshot(&source)?;
        assert_eq!(
            expected[Path::new("a/文件")],
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            destination(&target)?,
            OsString::from(format!("/D={}", target.display()))
        );
        assert!(
            compare(&expected, &target, Duration::ZERO)
                .unwrap_err()
                .to_string()
                .contains("omitted")
        );
        fs::create_dir_all(target.join("a"))?;
        assert!(destination(&target).is_err());
        fs::write(target.join("a/文件"), b"abc")?;
        fs::write(target.join("uninstaller"), b"extra")?;
        compare(&expected, &target, Duration::ZERO)?;
        fs::write(target.join("a/文件"), b"abd")?;
        assert!(
            compare(&expected, &target, Duration::ZERO)
                .unwrap_err()
                .to_string()
                .contains("differs")
        );
        Ok(())
    }
    #[test]
    fn unique_release_only() -> Result<()> {
        let d = tempfile::tempdir()?;
        let suffix = "-Windows-x64-Setup.exe";
        fs::write(d.path().join("bridge-desktop-windows-x64.zip"), [])?;
        assert!(single(d.path(), suffix, false).is_err());
        let one = d.path().join(format!("one{suffix}"));
        fs::write(&one, [])?;
        assert_eq!(single(d.path(), suffix, false)?, one);
        fs::write(d.path().join(format!("two{suffix}")), [])?;
        assert!(single(d.path(), suffix, false).is_err());
        Ok(())
    }
}
