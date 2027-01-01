//! Maintain application-only VNT snapshots, preserving unrecognized edits.
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
};

type Hashes = BTreeMap<PathBuf, String>;
fn hashes(root: &Path) -> Result<Hashes> {
    fn visit(root: &Path, dir: &Path, out: &mut Hashes) -> Result<()> {
        for item in fs::read_dir(dir)? {
            let item = item?;
            let path = item.path();
            let relative = path.strip_prefix(root)?;
            if relative == Path::new("target") || item.file_name() == ".DS_Store" {
                continue;
            }
            let ty = item.file_type()?;
            ensure!(
                !ty.is_symlink(),
                "unexpected VNT symlink: {}",
                path.display()
            );
            if ty.is_dir() {
                visit(root, &path, out)?;
            } else if ty.is_file() && relative != Path::new("source.json") {
                out.insert(
                    relative.to_owned(),
                    hex::encode(Sha256::digest(fs::read(&path)?)),
                );
            }
        }
        Ok(())
    }
    let mut result = Hashes::new();
    if root.try_exists()? {
        visit(root, root, &mut result)?;
    }
    Ok(result)
}
fn slash(path: &Path) -> Result<String> {
    Ok(path
        .to_str()
        .context("invalid UTF-8 VNT path")?
        .replace('\\', "/"))
}
fn manifest(files: &Hashes) -> Result<String> {
    // pathlib orders path components (e.g. a/b before a.rs), not joined strings.
    #[derive(Serialize)]
    struct Stamp<'a> {
        source: &'a str,
        revision: &'a str,
        sha256: Entries<'a>,
    }
    struct Entries<'a>(&'a Hashes);
    impl Serialize for Entries<'_> {
        fn serialize<S: serde::Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
            s.collect_map(
                self.0
                    .iter()
                    .map(|(p, v)| (p.to_string_lossy().replace('\\', "/"), v)),
            )
        }
    }
    let text = serde_json::to_string_pretty(&Stamp {
        source: "codex-mobile-bridge/native/bridge-vnt",
        revision: "aaf23b965f07b89e1c6a6a5948ea271490f57126",
        sha256: Entries(files),
    })?;
    let mut result = String::new();
    for c in text.chars() {
        if c.is_ascii() && c != '\x7f' {
            result.push(c)
        } else {
            for n in c.encode_utf16(&mut [0; 2]) {
                result.push_str(&format!("\\u{n:04x}"));
            }
        }
    }
    result.push('\n');
    Ok(result)
}
fn replace(path: &Path, data: &[u8]) -> Result<()> {
    let parent = path.parent().context("missing parent")?;
    fs::create_dir_all(parent)?;
    let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
    tmp.write_all(data)?;
    tmp.persist(path)?;
    Ok(())
}
fn sync(source: &Path, repos: &[PathBuf], check: bool) -> Result<()> {
    let files = hashes(source)?;
    ensure!(!files.is_empty(), "empty VNT source");
    for path in files.keys() {
        slash(path)?;
    }
    let expected = manifest(&files)?;
    for repo in repos {
        let dest = repo.join("third_party/bridge-vnt");
        for dir in [repo.join("third_party"), dest.clone()] {
            ensure!(
                !dir.is_symlink(),
                "unexpected VNT symlink: {}",
                dir.display()
            );
        }
        let current = hashes(&dest)?;
        let stamp = dest.join("source.json");
        if check {
            ensure!(
                fs::read_to_string(stamp)?.replace("\r\n", "\n") == expected,
                "stale VNT manifest: {}",
                repo.display()
            );
            ensure!(current == files, "stale VNT source: {}", repo.display());
        } else {
            #[derive(Deserialize)]
            struct Previous {
                sha256: BTreeMap<String, String>,
            }
            let previous = if stamp.is_file() {
                serde_json::from_slice::<Previous>(&fs::read(&stamp)?)?.sha256
            } else {
                BTreeMap::new()
            };
            for (name, digest) in &current {
                ensure!(
                    files.get(name) == Some(digest) || previous.get(&slash(name)?) == Some(digest),
                    "unexpected VNT snapshot edit: {}",
                    dest.join(name).display()
                );
            }
            for name in current.keys().filter(|name| !files.contains_key(*name)) {
                fs::remove_file(dest.join(name))?;
            }
            for (name, digest) in &files {
                if current.get(name) != Some(digest) {
                    let data = fs::read(source.join(name))?;
                    ensure!(
                        hex::encode(Sha256::digest(&data)) == *digest,
                        "VNT source changed during sync"
                    );
                    replace(&dest.join(name), &data)?;
                }
            }
            replace(&stamp, expected.as_bytes())?;
        }
        println!(
            "{}: {}",
            if check { "Verified" } else { "Synchronized" },
            dest.display()
        );
    }
    Ok(())
}
fn main() -> Result<()> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut repos = [
        root.join("../codex-mobile-bridge-app"),
        root.join("../codex-mobile-bridge-server"),
    ];
    let mut check = false;
    let mut args = std::env::args_os().skip(1);
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--check") => check = true,
            Some("--app" | "--server") => {
                repos[usize::from(arg == "--server")] =
                    args.next().context("repository required")?.into()
            }
            Some("--help" | "-h") => {
                println!("Usage: sync-vnt [--check] [--app PATH] [--server PATH]");
                return Ok(());
            }
            Some(a) if a.starts_with("--app=") => repos[0] = a[6..].into(),
            Some(a) if a.starts_with("--server=") => repos[1] = a[9..].into(),
            _ => bail!("unexpected argument: {arg:?}"),
        }
    }
    ensure!(
        repos.iter().all(|p| !p.as_os_str().is_empty()),
        "repository required"
    );
    sync(&root.join("native/bridge-vnt"), &repos, check)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn snapshot_lifecycle() -> Result<()> {
        let tmp = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.tmp");
        fs::create_dir_all(&tmp)?;
        let fixture = tempfile::tempdir_in(tmp)?;
        let root = fixture.path();
        let source = root.join("src");
        let repos = [root.join("app"), root.join("server")];
        fs::create_dir_all(source.join("target"))?;
        fs::create_dir_all(source.join("a"))?;
        for name in ["source.json", "target/ignore", "a/.DS_Store", "a/b", "a.rs"] {
            fs::write(source.join(name), "abc")?;
        }
        assert!(sync(&source, &repos, true).is_err());
        assert!(!repos[0].exists());
        sync(&source, &repos, false)?;
        sync(&source, &repos, true)?;
        let dest = repos[1].join("third_party/bridge-vnt");
        let stamp = dest.join("source.json");
        let text = fs::read_to_string(&stamp)?;
        assert_eq!(
            text,
            format!(
                "{{\n  \"source\": \"codex-mobile-bridge/native/bridge-vnt\",\n  \"revision\": \"aaf23b965f07b89e1c6a6a5948ea271490f57126\",\n  \"sha256\": {{\n    \"a/b\": \"{0}\",\n    \"a.rs\": \"{0}\"\n  }}\n}}\n",
                "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
            )
        );
        fs::write(&stamp, "{}")?;
        assert!(
            sync(&source, &repos, true)
                .unwrap_err()
                .to_string()
                .contains("stale VNT manifest")
        );
        fs::write(&stamp, text)?;
        fs::write(dest.join("a/b"), "edited")?;
        assert!(
            sync(&source, &repos, true)
                .unwrap_err()
                .to_string()
                .contains("stale VNT source")
        );
        assert!(
            sync(&source, &repos, false)
                .unwrap_err()
                .to_string()
                .contains("unexpected VNT snapshot edit")
        );
        assert_eq!(fs::read(dest.join("a/b"))?, b"edited");
        fs::write(dest.join("a/b"), "abc")?;
        fs::remove_file(source.join("a.rs"))?;
        fs::write(source.join("a/b"), "changed")?;
        sync(&source, &repos, false)?;
        sync(&source, &repos, true)?;
        assert!(!dest.join("a.rs").exists());
        assert_eq!(fs::read(dest.join("a/b"))?, b"changed");
        Ok(())
    }
}
