use super::*;
use std::{env, io, path::PathBuf};

fn staged_file(root: &Path, name: &str) -> Result<Value> {
    let path = root.join(name);
    ensure!(path.symlink_metadata()?.is_file(), "Invalid asset {name}");
    let mut digest = Sha256::new();
    let size = io::copy(&mut fs::File::open(&path)?, &mut digest)?;
    let sha256 = hex::encode(digest.finalize());
    if !matches!(name, MANIFEST | catalog::INSTALL_MANIFEST) {
        let sidecar = fs::read_to_string(root.join(format!("{name}.sha256")))?;
        ensure!(
            sidecar.trim_end() == format!("{sha256}  {name}"),
            "Invalid checksum for {name}"
        );
    }
    Ok(
        json!({"name":name,"browser_download_url":url(CURRENT,name),"size":size,
        "digest":format!("sha256:{sha256}")}),
    )
}

fn verify_staged_release(root: &Path, key: &[u8]) -> Result<()> {
    let download = fs::read(root.join(MANIFEST))?;
    let install = fs::read(root.join(catalog::INSTALL_MANIFEST))?;
    let mut assets = vec![
        staged_file(root, MANIFEST)?,
        staged_file(root, catalog::INSTALL_MANIFEST)?,
        staged_file(root, &catalog::setup_name(CURRENT))?,
    ];
    let targets = [
        ("windows", "win32", "x64", "zip"),
        ("linux", "linux", "x64", "tar.gz"),
        ("linux", "linux", "arm64", "tar.gz"),
        ("macos", "darwin", "x64", "zip"),
        ("macos", "darwin", "arm64", "zip"),
    ]
    .map(|(os, platform, arch, format)| Target {
        os,
        platform,
        arch,
        format,
    });
    for target in targets {
        assets.push(staged_file(root, &target.name())?);
        if target.os == "linux" {
            let name = format!("bridge-cli-linux-{}.tar.gz", target.arch);
            assets.push(staged_file(root, &name)?);
        }
    }
    let row = json!({"tag_name":format!("v{CURRENT}"),"draft":false,
        "prerelease":!Version::parse(CURRENT)?.stable(),"assets":assets});
    for target in targets {
        let (_, release) = Release::parse(&row, target)?.context("Missing Rust update target")?;
        release.verify(&download, key)?;
        if target.os == "windows" {
            release.verify_installer(&install, key)?;
        } else {
            ensure!(release.installer.is_none(), "Unexpected Windows installer");
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires all Rust release assets signed by the pinned publisher"]
fn staged_rust_release_verifies_every_published_target() -> Result<()> {
    let root =
        PathBuf::from(env::var_os("CMB_RUST_RELEASE_DIR").context("Missing signed release")?);
    verify_staged_release(&root, &catalog::release_key()?)
}

#[test]
#[ignore = "requires an isolated test publisher and its staged Rust packages"]
fn isolated_node_publisher_round_trip() -> Result<()> {
    let root = PathBuf::from(env::var_os("CMB_TEST_RUST_RELEASE").context("Missing test fixture")?);
    let test_key = fs::read(root.join("test-publisher.der"))?;
    let packages = root.join("packages");
    verify_staged_release(&packages, &test_key)?;
    ensure!(verify_staged_release(&packages, &catalog::release_key()?).is_err());
    Ok(())
}
