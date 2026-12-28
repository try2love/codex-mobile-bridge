//! Stage the shared, repository-owned phone scripts for DevEco; no SDK install.
#[path = "harmony_native_ui/mod.rs"]
mod native_ui;
#[allow(dead_code)]
#[path = "build-offline-shell.rs"]
mod offline_shell;

use anyhow::{Context, Result, bail, ensure};
use std::{
    env, fs,
    path::{Path, PathBuf},
};

const SCRIPTS: &[&str] = &[
    "channel-link.js",
    "mobile-ui.js",
    "mobile-clipboard.js",
    "mobile-system-bars.js",
];

const LICENSES: &[(&str, &str)] = &[
    ("LICENSE", "LICENSE"),
    ("NOTICE", "NOTICE"),
    ("mobile/NOTICE.md", "Mobile-NOTICE.md"),
    ("mobile/shared/cloud/LICENSE.upstream", "LICENSE.upstream"),
    (
        "native/bridge-vnt/vendor/vnt-core/LICENSE",
        "VNT-Apache-2.0.txt",
    ),
];

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

pub fn prepare(root: &Path, destination: &Path) -> Result<()> {
    fs::create_dir_all(destination)?;
    native_ui::prepare(root, destination)?;
    for name in SCRIPTS {
        fs::copy(
            root.join("mobile/shared/web").join(name),
            destination.join(name),
        )
        .with_context(|| format!("missing shared mobile script: {name}"))?;
    }
    fs::copy(
        root.join("mobile/shared/web/mobile-offline.js"),
        destination.join("mobile-offline.js"),
    )
    .context("missing shared mobile-offline.js")?;

    let licenses = destination.join("licenses");
    fs::create_dir_all(&licenses)?;
    for &(source, name) in LICENSES {
        fs::copy(root.join(source), licenses.join(name))
            .with_context(|| format!("missing license file: {source}"))?;
    }
    offline_shell::build(&root.join("web"), &destination.join("offline-shell"))?;
    Ok(())
}

fn parse_destination(
    root: &Path,
    mut args: impl Iterator<Item = String>,
) -> Result<Option<PathBuf>> {
    let usage = "Usage: prepare-harmony [--destination PATH]";
    let mut destination = root.join("mobile/harmony/entry/src/main/resources/rawfile/generated");
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                println!("{usage}");
                return Ok(None);
            }
            "--destination" => {
                let value = args.next().context("missing --destination value")?;
                ensure!(!value.is_empty(), "{usage}");
                destination = PathBuf::from(value);
            }
            other if other.starts_with("--destination=") => {
                let value = &other["--destination=".len()..];
                ensure!(!value.is_empty(), "{usage}");
                destination = PathBuf::from(value);
            }
            _ => bail!("{usage}"),
        }
    }
    Ok(Some(destination))
}

fn main() -> Result<()> {
    let root = repo_root();
    if let Some(destination) = parse_destination(&root, env::args().skip(1))? {
        prepare(&root, &destination)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stages_shared_phone_scripts_licenses_and_offline_shell_without_android_session() -> Result<()>
    {
        let root = repo_root();
        let tmp_base = root.join(".tmp");
        fs::create_dir_all(&tmp_base)?;
        let temp = tempfile::tempdir_in(&tmp_base)?;
        let dest = temp.path().join("generated");
        prepare(&root, &dest)?;

        for name in [
            "channel-link.js",
            "mobile-ui.js",
            "mobile-clipboard.js",
            "mobile-system-bars.js",
            "mobile-offline.js",
        ] {
            assert_eq!(
                fs::read(dest.join(name))?,
                fs::read(root.join("mobile/shared/web").join(name))?
            );
        }
        assert!(!dest.join("mobile-session.js").exists());
        for &(source, name) in LICENSES {
            assert_eq!(
                fs::read(dest.join("licenses").join(name))?,
                fs::read(root.join(source))?
            );
        }
        assert!(dest.join("offline-shell/manifest.json").is_file());
        assert!(dest.join("offline-shell/index.html").is_file());
        Ok(())
    }

    #[test]
    fn parses_default_and_custom_destinations() -> Result<()> {
        let root = Path::new("/fixture/repo");
        assert_eq!(
            parse_destination(root, std::iter::empty())?.unwrap(),
            root.join("mobile/harmony/entry/src/main/resources/rawfile/generated")
        );
        assert_eq!(
            parse_destination(
                root,
                ["--destination", "/tmp/out"].into_iter().map(str::to_owned)
            )?
            .unwrap(),
            PathBuf::from("/tmp/out")
        );
        assert_eq!(
            parse_destination(
                root,
                ["--destination=/tmp/eq"].into_iter().map(str::to_owned)
            )?
            .unwrap(),
            PathBuf::from("/tmp/eq")
        );
        assert!(parse_destination(root, ["--unknown"].into_iter().map(str::to_owned)).is_err());
        Ok(())
    }
}
