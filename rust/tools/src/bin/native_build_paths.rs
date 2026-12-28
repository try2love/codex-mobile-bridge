//! Stable compiler source paths for desktop and mobile native artifacts.
use anyhow::{Context, Result, bail, ensure};
use serde_json::json;
use std::{
    collections::BTreeMap,
    env, fs,
    path::{Path, PathBuf},
};

pub type EnvMap = BTreeMap<String, String>;

pub fn append_rust_flags(env_map: &mut EnvMap, extra: &[String]) {
    let mut existing: Vec<String> = match env_map.get("CARGO_ENCODED_RUSTFLAGS") {
        Some(encoded) if encoded.is_empty() => Vec::new(),
        Some(encoded) => encoded.split('\x1f').map(str::to_owned).collect(),
        None => env_map
            .get("RUSTFLAGS")
            .map(|raw| raw.split_whitespace().map(str::to_owned).collect())
            .unwrap_or_default(),
    };
    existing.extend(extra.iter().cloned());
    env_map.insert("CARGO_ENCODED_RUSTFLAGS".into(), existing.join("\x1f"));
    env_map.remove("RUSTFLAGS");
}

fn resolve_path(path: &Path) -> Result<String> {
    let resolved = if path.try_exists()? {
        fs::canonicalize(path)?
    } else {
        std::path::absolute(path)?
    };
    let text = resolved.to_str().context("non-Unicode native build path")?;
    #[cfg(windows)]
    let text = text.strip_prefix(r"\\?\").unwrap_or(text);
    Ok(text.to_owned())
}

pub fn build_environment_with_home(input: &EnvMap, home: &Path, root: &Path) -> Result<EnvMap> {
    let mut env_map = input.clone();
    let cargo_home = env_map
        .get("CARGO_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".cargo"));
    let rustup_home = env_map
        .get("RUSTUP_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".rustup"));

    let mut paths: Vec<(PathBuf, String)> = vec![
        (home.to_owned(), "home".into()),
        (cargo_home, "cargo".into()),
        (rustup_home, "rustup".into()),
    ];
    for key in [
        "RUNNER_TEMP",
        "CARGO_TARGET_DIR",
        "CMB_CLOUD_RUST_SYSROOT",
        "ANDROID_NDK_HOME",
        "CMB_CLOUD_OHOS_NATIVE",
    ] {
        if let Some(val) = env_map.get(key).filter(|s| !s.is_empty()) {
            paths.push((PathBuf::from(val), key.to_ascii_lowercase()));
        }
    }
    paths.push((root.to_owned(), "source".into()));

    let mut flags = Vec::new();
    for (value, label) in paths {
        let native = resolve_path(&value)?;
        flags.push(format!("--remap-path-prefix={native}=/bridge/{label}"));
        let forward = native.replace(std::path::MAIN_SEPARATOR, "/");
        if forward != native {
            flags.push(format!("--remap-path-prefix={forward}=/bridge/{label}"));
        }
    }
    append_rust_flags(&mut env_map, &flags);
    Ok(env_map)
}

fn main() -> Result<()> {
    let mut root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut extra = Vec::new();
    let mut json_mode = false;
    let mut args = env::args().skip(1);
    let usage = "Usage: native_build_paths [--root PATH] [--append FLAG]... [--json]";
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                println!("{usage}");
                return Ok(());
            }
            "--root" => {
                root = PathBuf::from(args.next().context("missing --root value")?);
            }
            "--append" => {
                extra.push(args.next().context("missing --append value")?);
            }
            "--json" => json_mode = true,
            other if other.starts_with("--root=") => {
                root = PathBuf::from(&other["--root=".len()..]);
            }
            other if other.starts_with("--append=") => {
                extra.push(other["--append=".len()..].to_owned());
            }
            _ => bail!("{usage}"),
        }
    }
    ensure!(!root.as_os_str().is_empty(), "{usage}");
    let home = env::home_dir().context("home directory required")?;
    let mut vars = EnvMap::new();
    for (key, value) in env::vars_os() {
        if let (Ok(k), Ok(v)) = (key.into_string(), value.into_string()) {
            vars.insert(k, v);
        }
    }
    if !extra.is_empty() {
        append_rust_flags(&mut vars, &extra);
    }
    let result = build_environment_with_home(&vars, &home, &root)?;
    let encoded = result
        .get("CARGO_ENCODED_RUSTFLAGS")
        .cloned()
        .unwrap_or_default();
    if json_mode {
        println!(
            "{}",
            json!({
                "CARGO_ENCODED_RUSTFLAGS": encoded,
                "removed": ["RUSTFLAGS"],
            })
        );
    } else {
        print!("{encoded}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_flags_and_remaps_source_and_dependency_paths_with_spaces() -> Result<()> {
        let input = EnvMap::from([
            ("RUSTFLAGS".into(), "-C opt-level=2".into()),
            ("CARGO_HOME".into(), "/fixture/user data/cargo".into()),
        ]);
        let result = build_environment_with_home(
            &input,
            Path::new("/fixture/home"),
            Path::new("/fixture/project with spaces"),
        )?;
        let flags: Vec<&str> = result["CARGO_ENCODED_RUSTFLAGS"].split('\x1f').collect();
        assert_eq!(&flags[..2], &["-C", "opt-level=2"]);
        let expected_cargo = format!(
            "--remap-path-prefix={}={}",
            resolve_path(Path::new("/fixture/user data/cargo"))?,
            "/bridge/cargo"
        );
        let expected_source = format!(
            "--remap-path-prefix={}={}",
            resolve_path(Path::new("/fixture/project with spaces"))?,
            "/bridge/source"
        );
        assert!(flags.contains(&expected_cargo.as_str()));
        assert!(flags.contains(&expected_source.as_str()));
        assert_eq!(input["RUSTFLAGS"], "-C opt-level=2");
        assert!(!result.contains_key("RUSTFLAGS"));
        Ok(())
    }

    #[test]
    fn encoded_flags_take_precedence_and_keep_sysroot_as_one_argument() -> Result<()> {
        let mut env_map = EnvMap::from([
            ("RUSTFLAGS".into(), "--ignored".into()),
            (
                "CARGO_ENCODED_RUSTFLAGS".into(),
                "-C\x1flinker=/fixture/linker path".into(),
            ),
        ]);
        append_rust_flags(&mut env_map, &["--sysroot=/fixture/sdk with spaces".into()]);
        let result = build_environment_with_home(
            &env_map,
            Path::new("/fixture/home"),
            Path::new("/fixture/project"),
        )?;
        let flags: Vec<&str> = result["CARGO_ENCODED_RUSTFLAGS"].split('\x1f').collect();
        assert_eq!(
            &flags[..3],
            &[
                "-C",
                "linker=/fixture/linker path",
                "--sysroot=/fixture/sdk with spaces"
            ]
        );
        assert!(!flags.contains(&"--ignored"));
        Ok(())
    }

    #[test]
    fn more_specific_checkout_map_follows_home() -> Result<()> {
        let result = build_environment_with_home(
            &EnvMap::new(),
            Path::new("/fixture/home"),
            Path::new("/fixture/home/project"),
        )?;
        let flags: Vec<&str> = result["CARGO_ENCODED_RUSTFLAGS"].split('\x1f').collect();
        let home_flag = format!(
            "--remap-path-prefix={}={}",
            resolve_path(Path::new("/fixture/home"))?,
            "/bridge/home"
        );
        let source_flag = format!(
            "--remap-path-prefix={}={}",
            resolve_path(Path::new("/fixture/home/project"))?,
            "/bridge/source"
        );
        let home_index = flags.iter().position(|f| *f == home_flag).unwrap();
        let source_index = flags.iter().position(|f| *f == source_flag).unwrap();
        assert!(home_index < source_index);
        Ok(())
    }
}
