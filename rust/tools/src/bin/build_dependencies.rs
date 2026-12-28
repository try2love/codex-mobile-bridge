//! Reviewed dependency identities; never learn an expected digest from a download.
use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    env, fs,
    io::Read,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, Deserialize)]
pub struct Entry {
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default, rename = "metadataUrl")]
    pub metadata_url: Option<String>,
    #[serde(default, rename = "downloadHost")]
    pub download_host: Option<String>,
    pub sha256: String,
}

pub fn manifest_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/build-dependencies.json")
}

pub fn load_entry(manifest: &Path, name: &str) -> Result<Entry> {
    ensure!(
        !manifest.is_symlink(),
        "unexpected dependency manifest symlink"
    );
    let map: BTreeMap<String, Entry> = serde_json::from_slice(&fs::read(manifest)?)
        .with_context(|| format!("invalid dependency manifest: {}", manifest.display()))?;
    map.get(name)
        .cloned()
        .with_context(|| format!("unknown reviewed dependency: {name}"))
}

pub fn verify_with_manifest(manifest: &Path, name: &str, path: &Path) -> Result<()> {
    let entry = load_entry(manifest, name)?;
    ensure!(!path.is_symlink(), "unexpected dependency artifact symlink");
    let mut file = fs::File::open(path)
        .with_context(|| format!("missing dependency artifact: {}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 1024 * 1024];
    loop {
        let count = file.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        hasher.update(&buffer[..count]);
    }
    let digest = hex::encode(hasher.finalize());
    ensure!(
        digest == entry.sha256,
        "Dependency checksum mismatch: {name}"
    );
    Ok(())
}

fn run_args(manifest: &Path, mut args: impl Iterator<Item = String>) -> Result<Option<String>> {
    let usage = "Usage: build_dependencies <url|verify> <name> [path]";
    let Some(first) = args.next() else {
        bail!("{usage}");
    };
    if matches!(first.as_str(), "-h" | "--help") {
        return Ok(Some(usage.to_owned()));
    }
    let name = args.next().context(usage)?;
    match first.as_str() {
        "url" => {
            ensure!(args.next().is_none(), "{usage}");
            let url = load_entry(manifest, &name)?
                .url
                .with_context(|| format!("dependency has no direct url: {name}"))?;
            Ok(Some(url))
        }
        "entry" => {
            ensure!(args.next().is_none(), "{usage}");
            let raw: serde_json::Value = serde_json::from_slice(&fs::read(manifest)?)?;
            let entry = raw
                .get(&name)
                .with_context(|| format!("unknown reviewed dependency: {name}"))?;
            Ok(Some(serde_json::to_string(entry)?))
        }
        "verify" => {
            let file = args.next().context("verify requires a file path")?;
            ensure!(args.next().is_none(), "{usage}");
            verify_with_manifest(manifest, &name, Path::new(&file))?;
            Ok(None)
        }
        _ => bail!("{usage}"),
    }
}

fn main() -> Result<()> {
    if let Some(output) = run_args(&manifest_path(), env::args().skip(1))? {
        println!("{output}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn temp() -> Result<tempfile::TempDir> {
        let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.tmp");
        fs::create_dir_all(&base)?;
        Ok(tempfile::Builder::new()
            .prefix("dependency-check-")
            .tempdir_in(base)?)
    }

    #[test]
    fn modified_truncated_and_unknown_downloads_are_rejected() -> Result<()> {
        let tmp = temp()?;
        let expected = b"reviewed artifact\x00\r\n";
        let manifest = tmp.path().join("build-dependencies.json");
        let artifact = tmp.path().join("artifact");
        fs::write(
            &manifest,
            json!({
                "fixture": {
                    "url": "https://example.invalid/artifact",
                    "sha256": hex::encode(Sha256::digest(expected)),
                }
            })
            .to_string(),
        )?;
        fs::write(&artifact, expected)?;

        assert_eq!(
            run_args(&manifest, ["url", "fixture"].into_iter().map(str::to_owned))?.as_deref(),
            Some("https://example.invalid/artifact")
        );
        assert!(
            run_args(
                &manifest,
                ["verify", "fixture", artifact.to_str().unwrap()]
                    .into_iter()
                    .map(str::to_owned)
            )?
            .is_none()
        );

        for altered in [
            &b""[..],
            &expected[..expected.len() - 1],
            &[expected.as_slice(), b"extra"].concat(),
            b"untrusted download",
        ] {
            fs::write(&artifact, altered)?;
            let err = verify_with_manifest(&manifest, "fixture", &artifact).unwrap_err();
            assert!(err.to_string().contains("checksum mismatch"), "{err}");
        }

        fs::write(&artifact, expected)?;
        assert!(verify_with_manifest(&manifest, "not-a-reviewed-dependency", &artifact).is_err());
        assert!(
            run_args(
                &manifest,
                ["verify", "fixture"].into_iter().map(str::to_owned)
            )
            .unwrap_err()
            .to_string()
            .contains("verify requires a file path")
        );
        assert!(
            run_args(
                &manifest_path(),
                ["url", "android-zxing"].into_iter().map(str::to_owned)
            )?
            .unwrap()
            .starts_with("https://")
        );
        assert!(
            run_args(
                &manifest_path(),
                ["url", "harmony-commandline-tools"]
                    .into_iter()
                    .map(str::to_owned)
            )
            .is_err()
        );
        assert!(
            run_args(
                &manifest_path(),
                ["entry", "harmony-commandline-tools"]
                    .into_iter()
                    .map(str::to_owned)
            )?
            .unwrap()
            .contains("metadataUrl")
        );
        Ok(())
    }
}
