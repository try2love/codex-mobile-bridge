//! Cross-platform ZIP helpers using built-in OS tools without adding external crates.
use anyhow::{Context, Result, bail, ensure};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

pub fn validate_member_name(name: &str) -> Result<()> {
    ensure!(
        !name.is_empty()
            && !name.starts_with('/')
            && !name.starts_with('-')
            && !name.contains('\\')
            && !name.contains(['\0', '\r', '\n'])
            && !name
                .split('/')
                .any(|p| p.is_empty() || p == "." || p == ".."),
        "Unsafe ZIP member name: {name}"
    );
    Ok(())
}

pub fn create_zip_from_root(root: &Path, members: &[String], destination: &Path) -> Result<()> {
    ensure!(!members.is_empty(), "Cannot create an empty ZIP archive");
    for name in members {
        validate_member_name(name)?;
    }
    if let Some(parent) = destination.parent() {
        fs::create_dir_all(parent)?;
    }
    let dest = std::path::absolute(destination)?;
    if dest.exists() {
        fs::remove_file(&dest)?;
    }
    if cfg!(any(windows, target_os = "macos")) {
        let tmp_parent = dest.parent().context("missing destination parent")?;
        let mut list = tempfile::NamedTempFile::new_in(tmp_parent)?;
        for name in members {
            use std::io::Write;
            writeln!(list, "{name}")?;
        }
        let out = Command::new("tar")
            .current_dir(root)
            .args(["--format=zip", "-cf"])
            .arg(&dest)
            .arg("-T")
            .arg(list.path())
            .output()
            .context("failed to run tar --format=zip")?;
        ensure!(
            out.status.success(),
            "tar --format=zip failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    } else {
        use std::io::Write;
        let mut child = Command::new("zip")
            .current_dir(root)
            .args(["-q", "-@"])
            .arg(&dest)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .context("failed to run zip")?;
        if let Some(mut stdin) = child.stdin.take() {
            for name in members {
                writeln!(stdin, "{name}")?;
            }
        }
        let out = child.wait_with_output()?;
        ensure!(
            out.status.success(),
            "zip failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(())
}

pub fn test_zip_integrity(archive: &Path) -> Result<()> {
    ensure!(
        archive.is_file(),
        "Missing ZIP archive: {}",
        archive.display()
    );
    if cfg!(windows) {
        const SCRIPT: &str = r#"
$ErrorActionPreference='Stop'
Add-Type -AssemblyName System.IO.Compression.FileSystem
$zip=[IO.Compression.ZipFile]::OpenRead($env:CMB_ZIP)
try {
  $buf = New-Object byte[] 65536
  foreach($entry in $zip.Entries) {
    $s = $entry.Open()
    try { while ($s.Read($buf, 0, $buf.Length) -gt 0) {} } finally { $s.Dispose() }
  }
} finally { $zip.Dispose() }
"#;
        let out = Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-Command", SCRIPT])
            .env("CMB_ZIP", archive)
            .output()
            .context("failed to run powershell ZIP integrity check")?;
        ensure!(
            out.status.success(),
            "Invalid ZIP archive {}: {}",
            archive.display(),
            String::from_utf8_lossy(&out.stderr).trim()
        );
    } else {
        let out = Command::new("unzip")
            .arg("-tq")
            .arg(archive)
            .output()
            .context("failed to run unzip -tq")?;
        ensure!(
            out.status.success(),
            "Invalid ZIP archive {}: {}",
            archive.display(),
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(())
}

pub fn list_zip_members(archive: &Path) -> Result<Vec<String>> {
    ensure!(
        archive.is_file(),
        "Missing ZIP archive: {}",
        archive.display()
    );
    let out = if cfg!(windows) {
        Command::new("tar").arg("-tf").arg(archive).output()?
    } else {
        Command::new("unzip").arg("-Z1").arg(archive).output()?
    };
    ensure!(
        out.status.success(),
        "Failed to list ZIP {}: {}",
        archive.display(),
        String::from_utf8_lossy(&out.stderr).trim()
    );
    let text = String::from_utf8(out.stdout)?;
    Ok(text
        .lines()
        .map(|l| l.trim_end_matches('\r'))
        .filter(|l| !l.is_empty())
        .map(str::to_owned)
        .collect())
}

pub fn read_zip_member(archive: &Path, member: &str) -> Result<Vec<u8>> {
    validate_member_name(member)?;
    ensure!(
        archive.is_file(),
        "Missing ZIP archive: {}",
        archive.display()
    );
    let out = if cfg!(windows) {
        Command::new("tar")
            .arg("-xOf")
            .arg(archive)
            .arg("--")
            .arg(member)
            .output()?
    } else {
        let mut escaped = String::with_capacity(member.len());
        for ch in member.chars() {
            if matches!(ch, '[' | ']' | '*' | '?' | '\\') {
                escaped.push('\\');
            }
            escaped.push(ch);
        }
        Command::new("unzip")
            .arg("-p")
            .arg(archive)
            .arg(escaped)
            .output()?
    };
    if !out.status.success() {
        bail!(
            "Missing or unreadable ZIP entry {member} in {}: {}",
            archive.display(),
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(out.stdout)
}

pub fn extract_zip(archive: &Path, destination: &Path) -> Result<()> {
    test_zip_integrity(archive)?;
    for member in list_zip_members(archive)? {
        let trimmed = member.trim_end_matches('/');
        if !trimmed.is_empty() {
            validate_member_name(trimmed)?;
        }
    }
    fs::create_dir_all(destination)?;
    let out = if cfg!(windows) {
        Command::new("tar")
            .arg("-xf")
            .arg(archive)
            .arg("-C")
            .arg(destination)
            .output()?
    } else {
        Command::new("unzip")
            .arg("-q")
            .arg(archive)
            .arg("-d")
            .arg(destination)
            .output()?
    };
    ensure!(
        out.status.success(),
        "Failed to extract ZIP {}: {}",
        archive.display(),
        String::from_utf8_lossy(&out.stderr).trim()
    );
    Ok(())
}

pub fn collect_files_sorted(base: &Path) -> Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    if !base.exists() {
        return Ok(out);
    }
    let mut stack = vec![base.to_owned()];
    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(&dir)? {
            let entry = entry?;
            let ty = entry.file_type()?;
            let path = entry.path();
            if ty.is_dir() {
                stack.push(path);
            } else if ty.is_file() {
                out.push(path);
            }
        }
    }
    out.sort();
    Ok(out)
}
