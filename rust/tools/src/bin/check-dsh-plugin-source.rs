//! Compare the bundled plugin to local Git objects, never the upstream working tree.
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs,
    path::{Component, Path, PathBuf},
    process::Command,
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Lock {
    commit: String,
    files: BTreeMap<String, String>,
    manifest_fields: Vec<String>,
    #[serde(default)]
    manifest_overrides: BTreeMap<String, Override>,
}
#[derive(Deserialize)]
struct Override {
    upstream: Value,
    bundled: Value,
}

fn verify(source: &Path, root: &Path) -> Result<String> {
    let base = root.join("bridge/clients/deepseek");
    let lock: Lock = serde_json::from_slice(&fs::read(base.join("plugin-source.json"))?)?;
    let commit = lock.commit;
    ensure!(
        matches!(commit.len(), 40 | 64) && commit.bytes().all(|v| v.is_ascii_hexdigit()),
        "invalid DSH commit"
    );
    let original = |name: &str| -> Result<Vec<u8>> {
        let result = Command::new("git")
            .arg("-C")
            .arg(source)
            .args(["cat-file", "blob", &format!("{commit}:{name}")])
            .env("GIT_NO_LAZY_FETCH", "1")
            .env("GIT_TERMINAL_PROMPT", "0")
            .output()?;
        ensure!(
            result.status.success(),
            "missing DSH source object {commit}:{name}"
        );
        Ok(result.stdout)
    };
    for (name, target) in lock.files {
        ensure!(
            Path::new(&target)
                .components()
                .all(|c| matches!(c, Component::Normal(_))),
            "invalid DSH path: {target}"
        );
        let path = root
            .join(&target)
            .canonicalize()
            .with_context(|| target.clone())?;
        ensure!(
            path.starts_with(root.canonicalize()?),
            "invalid DSH path: {target}"
        );
        ensure!(
            fs::read(path)? == original(&name)?,
            "DSH plugin source drift: {target}"
        );
    }
    let upstream: Value = serde_json::from_slice(&original("package.json")?)?;
    let bundled: Value = serde_json::from_slice(&fs::read(base.join("plugin/package.json"))?)?;
    ensure!(
        upstream.is_object() && bundled.is_object(),
        "invalid DSH manifest"
    );
    for field in &lock.manifest_fields {
        ensure!(
            upstream[field] == bundled[field],
            "DSH plugin manifest drift: {field}"
        );
    }
    for (field, change) in lock.manifest_overrides {
        ensure!(
            !lock.manifest_fields.contains(&field)
                && upstream[&field] == change.upstream
                && bundled[&field] == change.bundled,
            "DSH plugin reviewed manifest override drift: {field}"
        );
    }
    Ok(commit)
}
fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let usage = "Usage: check-dsh-plugin-source --plugin-repo PATH";
    let first = args.next().context(usage)?;
    if first == "--help" || first == "-h" {
        println!("{usage}");
        return Ok(());
    }
    let source = if first == "--plugin-repo" {
        PathBuf::from(args.next().context(usage)?)
    } else {
        PathBuf::from(
            first
                .to_str()
                .and_then(|a| a.strip_prefix("--plugin-repo="))
                .context(usage)?,
        )
    };
    ensure!(
        args.next().is_none() && !source.as_os_str().is_empty(),
        "{usage}"
    );
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    println!(
        "DSH bundled source matches independent repository commit {}",
        verify(&source, &root)?
    );
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn pinned_objects_and_drift() -> Result<()> {
        let tmp = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.tmp");
        fs::create_dir_all(&tmp)?;
        let fixture = tempfile::tempdir_in(tmp)?;
        let root = fixture.path();
        let repo = root.join("source");
        fs::create_dir(&repo)?;
        let git = |args: &[&str]| -> Result<String> {
            let out = Command::new("git")
                .arg("-C")
                .arg(&repo)
                .args(args)
                .output()?;
            ensure!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
            Ok(String::from_utf8(out.stdout)?.trim().into())
        };
        git(&["init", "-q"])?;
        let pkg = r#"{"version":"0.2.0"}"#;
        fs::write(repo.join("host.mjs"), "original")?;
        fs::write(repo.join("package.json"), pkg)?;
        git(&["add", "host.mjs", "package.json"])?;
        // A detached tree exercises the same <object>:<path> lookup without committing.
        let id = git(&["write-tree"])?;
        fs::write(repo.join("host.mjs"), "uncommitted drift ignored")?;
        let base = root.join("bridge/clients/deepseek");
        fs::create_dir_all(base.join("plugin"))?;
        let manifest = base.join("plugin/package.json");
        let host = root.join("host.mjs");
        let pin = base.join("plugin-source.json");
        let mut lock =
            json!({"commit":id,"files":{"host.mjs":"host.mjs"},"manifestFields":["version"]});
        fs::write(&pin, lock.to_string())?;
        fs::write(&manifest, pkg)?;
        fs::write(&host, "original")?;
        let check = || verify(&repo, root);
        assert_eq!(check()?, id);
        fs::write(&host, "unexpected")?;
        assert!(check().unwrap_err().to_string().contains("source drift"));
        fs::write(&host, "original")?;
        fs::write(&manifest, r#"{"version":"0.3.0"}"#)?;
        assert!(check().unwrap_err().to_string().contains("manifest drift"));
        lock["manifestOverrides"] = json!({"engines":{"upstream":null,"bundled":{"dsh":"*"}}});
        fs::write(&pin, lock.to_string())?;
        let good = r#"{"version":"0.2.0","engines":{"dsh":"*"}}"#;
        fs::write(&manifest, good)?;
        assert_eq!(check()?, id);
        fs::write(&manifest, good.replace('*', "1.0.0"))?;
        assert!(check().unwrap_err().to_string().contains("override drift"));
        fs::write(&manifest, good)?;
        lock["manifestOverrides"]["engines"]["upstream"] = json!({"dsh":"invented-origin"});
        fs::write(&pin, lock.to_string())?;
        assert!(check().unwrap_err().to_string().contains("override drift"));
        lock["manifestOverrides"] = json!({"version":{"upstream":"0.2.0","bundled":"0.2.0"}});
        fs::write(&pin, lock.to_string())?;
        assert!(check().unwrap_err().to_string().contains("override drift"));
        Ok(())
    }
}
