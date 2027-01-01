//! Build and package the locked VNT helper with both licenses and source.
use anyhow::{Context, Result, ensure};
use std::{
    collections::BTreeMap,
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

type Vars = BTreeMap<String, String>;
fn flags(vars: &Vars, home: &Path, root: &Path) -> Result<String> {
    let mut flags: Vec<_> = match vars.get("CARGO_ENCODED_RUSTFLAGS") {
        Some(v) if v.is_empty() => vec![],
        Some(v) => v.split('\x1f').map(str::to_owned).collect(),
        None => vars
            .get("RUSTFLAGS")
            .map(|raw| raw.split_whitespace().map(str::to_owned).collect())
            .unwrap_or_default(),
    };
    let mut paths = vec![(home.to_owned(), "home".to_owned())];
    for (key, label) in [("CARGO_HOME", "cargo"), ("RUSTUP_HOME", "rustup")] {
        paths.push((
            vars.get(key)
                .map(PathBuf::from)
                .unwrap_or_else(|| home.join(format!(".{label}"))),
            label.into(),
        ));
    }
    for key in [
        "RUNNER_TEMP",
        "CARGO_TARGET_DIR",
        "CMB_CLOUD_RUST_SYSROOT",
        "ANDROID_NDK_HOME",
        "CMB_CLOUD_OHOS_NATIVE",
    ] {
        if let Some(value) = vars.get(key).filter(|s| !s.is_empty()) {
            paths.push((PathBuf::from(value), key.to_ascii_lowercase()));
        }
    }
    paths.push((root.to_owned(), "source".into()));
    for (p, label) in paths {
        let resolved = if p.try_exists()? {
            p.canonicalize()?
        } else {
            std::path::absolute(&p)?
        };
        let path = resolved.to_str().context("non-Unicode build prefix")?;
        #[cfg(windows)]
        let path = path.strip_prefix(r"\\?\").unwrap_or(path);
        flags.push(format!("--remap-path-prefix={path}=/bridge/{label}"));
        let forward = path.replace(std::path::MAIN_SEPARATOR, "/");
        if forward != path {
            flags.push(format!("--remap-path-prefix={forward}=/bridge/{label}"));
        }
    }
    Ok(flags.join("\x1f"))
}
fn sources(dir: &Path, base: &Path, entries: &mut Vec<PathBuf>) -> Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        if entry.file_name() == "target" {
            continue;
        }
        let ty = entry.file_type()?;
        let path = entry.path();
        if ty.is_dir() {
            sources(&path, base, entries)?;
        } else if path.is_file() {
            entries.push(path.strip_prefix(base)?.to_owned());
        }
    }
    Ok(())
}
fn package(native: &Path, cargo_target: &Path, target: &Path) -> Result<()> {
    let src = native.join("bridge-vnt");
    fs::create_dir_all(target)?;
    let name = format!("bridge-vnt{}", env::consts::EXE_SUFFIX);
    let binary = cargo_target.join("release").join(&name);
    let packaged = target.join(name);
    if !packaged.is_file() || fs::read(&binary)? != fs::read(&packaged)? {
        fs::copy(binary, &packaged)?;
    }
    fs::copy(
        src.join("vendor/vnt-core/LICENSE"),
        target.join("VNT-Apache-2.0.txt"),
    )?;
    fs::copy(src.join("LICENSE"), target.join("Bridge-VNT-LICENSE.txt"))?;
    let mut entries = vec![];
    sources(&src, native, &mut entries)?;
    entries.sort();
    let mut cmd = Command::new("tar");
    cmd.arg("-czf")
        .arg(target.join("bridge-vnt-source.tar.gz"))
        .arg("-C")
        .arg(native);
    // Keep long Windows command lines below CreateProcess's limit.
    let mut list = tempfile::NamedTempFile::new_in(target)?;
    for entry in entries {
        use std::io::Write;
        let name = entry
            .to_str()
            .context("invalid source path")?
            .replace(std::path::MAIN_SEPARATOR, "/");
        ensure!(!name.contains(['\n', '\r']), "invalid archive path");
        writeln!(list, "{name}")?;
    }
    ensure!(
        cmd.arg("-T").arg(list.path()).status()?.success(),
        "cannot archive VNT sources"
    );
    println!("VNT helper: {}", packaged.display());
    Ok(())
}
fn main() -> Result<()> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let native = root.join("native");
    let src = native.join("bridge-vnt");
    let home = env::home_dir().context("home directory required")?;
    let keys = [
        "CARGO_ENCODED_RUSTFLAGS",
        "RUSTFLAGS",
        "CARGO_HOME",
        "RUSTUP_HOME",
        "RUNNER_TEMP",
        "CARGO_TARGET_DIR",
        "CMB_CLOUD_RUST_SYSROOT",
        "ANDROID_NDK_HOME",
        "CMB_CLOUD_OHOS_NATIVE",
    ];
    let mut vars = Vars::new();
    for key in keys {
        if let Some(v) = env::var_os(key) {
            vars.insert(
                key.into(),
                v.into_string()
                    .map_err(|_| anyhow::anyhow!("invalid {key}"))?,
            );
        }
    }
    let path = env::var_os("PATH").context("PATH required")?;
    let cargo_target = env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| src.join("target"));
    let status = Command::new("cargo")
        .args(["build", "--release", "--locked", "--manifest-path"])
        .arg(src.join("Cargo.toml"))
        .arg("--target-dir")
        .arg(&cargo_target)
        .env(
            "PATH",
            env::join_paths(
                std::iter::once(home.join(".cargo/bin")).chain(env::split_paths(&path)),
            )?,
        )
        .env_remove("RUSTFLAGS")
        .env("CARGO_ENCODED_RUSTFLAGS", flags(&vars, &home, &root)?)
        .status()?;
    ensure!(status.success(), "VNT build failed");
    package(&native, &cargo_target, &root.join("dist/vnt"))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn private_paths_and_encoded_precedence() -> Result<()> {
        let mut vars = Vars::from([
            ("RUSTFLAGS".into(), "-C opt-level=1".into()),
            ("RUNNER_TEMP".into(), "runner temp".into()),
            ("CARGO_HOME".into(), "user data/cargo".into()),
        ]);
        let build = |vars: &Vars| flags(vars, Path::new("test home"), Path::new("project dir"));
        let value = build(&vars)?;
        assert!(value.contains("user data/cargo=/bridge/cargo"));
        assert!(value.find("=/bridge/home").unwrap() < value.find("=/bridge/source").unwrap());
        assert!(value.starts_with("-C\x1fopt-level=1\x1f"));
        assert!(value.contains("runner temp=/bridge/runner_temp"));
        assert!(value.ends_with("project dir=/bridge/source"));
        vars.insert(
            "CARGO_ENCODED_RUSTFLAGS".into(),
            "-C\x1flink-arg=a b".into(),
        );
        let encoded = build(&vars)?;
        assert!(encoded.starts_with("-C\x1flink-arg=a b\x1f"));
        assert!(!encoded.contains("opt-level"));
        Ok(())
    }
    #[test]
    fn contains_sources_licenses_and_binary_not_targets() -> Result<()> {
        let tmp = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.tmp");
        fs::create_dir_all(&tmp)?;
        let fixture = tempfile::tempdir_in(tmp)?;
        let native = fixture.path();
        let src = native.join("bridge-vnt");
        let cargo_target = native.join("shared target");
        let dest = native.join("out");
        for d in ["vendor/vnt-core/target", "target/release", "src"] {
            fs::create_dir_all(src.join(d))?;
        }
        let name = format!("bridge-vnt{}", env::consts::EXE_SUFFIX);
        fs::create_dir_all(cargo_target.join("release"))?;
        fs::write(cargo_target.join("release").join(&name), "binary")?;
        fs::write(src.join("target/release").join(&name), "stale")?;
        for p in [
            "vendor/vnt-core/LICENSE",
            "LICENSE",
            "src/main.rs",
            "vendor/vnt-core/target/omit",
        ] {
            fs::write(src.join(p), p)?;
        }
        package(native, &cargo_target, &dest)?;
        assert_eq!(fs::read(dest.join(&name))?, b"binary");
        assert_eq!(
            fs::read(dest.join("VNT-Apache-2.0.txt"))?,
            b"vendor/vnt-core/LICENSE"
        );
        assert_eq!(fs::read(dest.join("Bridge-VNT-LICENSE.txt"))?, b"LICENSE");
        let out = Command::new("tar")
            .arg("-tzf")
            .arg(dest.join("bridge-vnt-source.tar.gz"))
            .output()?;
        ensure!(out.status.success(), "tar list failed");
        let names = String::from_utf8(out.stdout)?;
        assert_eq!(
            names.lines().collect::<Vec<_>>(),
            [
                "bridge-vnt/LICENSE",
                "bridge-vnt/src/main.rs",
                "bridge-vnt/vendor/vnt-core/LICENSE"
            ]
        );
        Ok(())
    }
}
