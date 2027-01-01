//! Build native cloud libraries with an existing Rust/Android/Xcode toolchain.
#[allow(dead_code)]
#[path = "build_dependencies.rs"]
mod build_dependencies;
#[allow(dead_code)]
#[path = "mobile_zip/mod.rs"]
mod mobile_zip;
#[allow(dead_code)]
#[path = "native_build_paths.rs"]
mod native_build_paths;

use anyhow::{Context, Result, bail, ensure};
use native_build_paths::{EnvMap, append_rust_flags, build_environment_with_home};
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn target_triple(platform: &str) -> Result<&'static str> {
    match platform {
        "android" => Ok("aarch64-linux-android"),
        "ios-sim" => Ok("aarch64-apple-ios-sim"),
        "ios" => Ok("aarch64-apple-ios"),
        "harmony" => Ok("aarch64-unknown-linux-ohos"),
        _ => bail!(
            "Unsupported platform {platform:?}; expected one of: android, ios-sim, ios, harmony"
        ),
    }
}

fn which_in_path(tool: &str, path_value: Option<&str>) -> Option<PathBuf> {
    let path_str = path_value?;
    let exts: Vec<String> = if cfg!(windows) {
        env::var("PATHEXT")
            .unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".to_owned())
            .split(';')
            .filter(|s| !s.is_empty())
            .map(str::to_ascii_lowercase)
            .collect()
    } else {
        Vec::new()
    };
    for dir in env::split_paths(path_str) {
        let direct = dir.join(tool);
        if direct.is_file() {
            return Some(direct);
        }
        if cfg!(windows) {
            for ext in &exts {
                let candidate = dir.join(format!("{tool}{ext}"));
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }
    None
}

fn resolve_abs(path: &Path) -> Result<PathBuf> {
    if path.try_exists()? {
        Ok(fs::canonicalize(path)?)
    } else {
        Ok(std::path::absolute(path)?)
    }
}

fn clean_display(path: &Path) -> Result<String> {
    let resolved = resolve_abs(path)?;
    let text = resolved.to_str().context("non-UTF-8 build path")?;
    #[cfg(windows)]
    let text = text.strip_prefix(r"\\?\").unwrap_or(text);
    Ok(text.to_owned())
}

fn shell_quote(value: &str) -> String {
    if !value.is_empty()
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"@%+=:,./-_".contains(&b))
    {
        return value.to_owned();
    }
    format!("'{}'", value.replace('\'', "'\"'\"'"))
}

fn prepare_build_environment<F>(
    input_env: &EnvMap,
    home: &Path,
    root: &Path,
    work: &Path,
    target: &str,
    query_target_libdir: F,
) -> Result<EnvMap>
where
    F: FnOnce(&EnvMap, &str) -> Result<PathBuf>,
{
    let mut env_map = input_env.clone();
    let local = root.join(".local/tools/rust");
    let local_cargo = local
        .join("cargo/bin")
        .join(format!("cargo{}", env::consts::EXE_SUFFIX));
    if which_in_path("cargo", env_map.get("PATH").map(String::as_str)).is_none()
        && local_cargo.is_file()
    {
        let joined = env::join_paths(std::iter::once(local.join("cargo/bin")).chain(
            env::split_paths(env_map.get("PATH").map(String::as_str).unwrap_or_default()),
        ))?
        .into_string()
        .map_err(|_| anyhow::anyhow!("non-UTF-8 PATH"))?;
        env_map.insert("PATH".into(), joined);
        env_map
            .entry("CARGO_HOME".into())
            .or_insert_with(|| local.join("cargo").to_string_lossy().into_owned());
        env_map
            .entry("RUSTUP_HOME".into())
            .or_insert_with(|| local.join("rustup").to_string_lossy().into_owned());
    }
    ensure!(
        which_in_path("cargo", env_map.get("PATH").map(String::as_str)).is_some(),
        "An existing Rust toolchain is required; no toolchain will be installed."
    );

    let mut library = query_target_libdir(&env_map, target)?;
    let sysroot = if target.ends_with("-ohos") {
        env_map
            .get("CMB_CLOUD_RUST_SYSROOT")
            .filter(|v| !v.is_empty())
            .cloned()
    } else {
        None
    };
    if let Some(sysroot_raw) = sysroot {
        let sysroot_path = PathBuf::from(&sysroot_raw);
        library = sysroot_path.join("lib/rustlib").join(target).join("lib");
        append_rust_flags(
            &mut env_map,
            &[format!("--sysroot={}", clean_display(&sysroot_path)?)],
        );
    }
    ensure!(
        library.is_dir(),
        "Rust target is not installed: {target}. Install it explicitly before building."
    );

    let target_dir = match env_map.get("CARGO_TARGET_DIR").filter(|s| !s.is_empty()) {
        Some(raw) => {
            let p = PathBuf::from(raw);
            if p.is_absolute() { p } else { root.join(p) }
        }
        None => work.join("target"),
    };
    env_map.insert(
        "CARGO_TARGET_DIR".into(),
        target_dir.to_string_lossy().into_owned(),
    );
    if target.ends_with("apple-ios") || target.ends_with("apple-ios-sim") {
        env_map
            .entry("IPHONEOS_DEPLOYMENT_TARGET".into())
            .or_insert_with(|| "15.0".into());
    }
    build_environment_with_home(&env_map, home, root)
}

fn rustc_target_libdir(env_map: &EnvMap, target: &str) -> Result<PathBuf> {
    let rustc = which_in_path("rustc", env_map.get("PATH").map(String::as_str))
        .unwrap_or_else(|| PathBuf::from("rustc"));
    let mut cmd = Command::new(rustc);
    cmd.args(["--print", "target-libdir", "--target", target])
        .env_clear()
        .envs(env_map);
    let out = cmd
        .output()
        .context("failed to invoke rustc --print target-libdir")?;
    ensure!(
        out.status.success(),
        "rustc --print target-libdir failed: {}",
        String::from_utf8_lossy(&out.stderr).trim()
    );
    Ok(PathBuf::from(String::from_utf8(out.stdout)?.trim()))
}

#[derive(Debug)]
struct CliOptions {
    platform: String,
    output_dir: PathBuf,
    debug: bool,
    ndk: Option<PathBuf>,
    verifier_aar: Option<PathBuf>,
    kotlin_jar: Option<PathBuf>,
    ohos_native: Option<PathBuf>,
}

impl CliOptions {
    fn parse(
        root: &Path,
        env_map: &EnvMap,
        mut args: impl Iterator<Item = String>,
    ) -> Result<Option<Self>> {
        let usage = "Usage: build-mobile-cloud-prototype <android|ios-sim|ios|harmony> [--output-dir PATH] [--debug] [--ndk PATH] [--verifier-aar PATH] [--kotlin-jar PATH] [--ohos-native PATH]";
        let mut platform = None;
        let mut output_dir = root.join("dist/mobile-cloud");
        let mut debug = false;
        let mut ndk = env_map
            .get("ANDROID_NDK_HOME")
            .filter(|s| !s.is_empty())
            .map(PathBuf::from);
        let mut verifier_aar = env_map
            .get("CMB_CLOUD_VERIFIER_AAR")
            .filter(|s| !s.is_empty())
            .map(PathBuf::from);
        let mut kotlin_jar = env_map
            .get("CMB_CLOUD_KOTLIN_JAR")
            .filter(|s| !s.is_empty())
            .map(PathBuf::from);
        let mut ohos_native = env_map
            .get("CMB_CLOUD_OHOS_NATIVE")
            .filter(|s| !s.is_empty())
            .map(PathBuf::from);

        while let Some(arg) = args.next() {
            if matches!(arg.as_str(), "-h" | "--help") {
                println!("{usage}");
                return Ok(None);
            }
            if arg == "--debug" {
                debug = true;
                continue;
            }
            let (opt, inline) = arg
                .split_once('=')
                .map_or((arg.as_str(), None), |(k, v)| (k, Some(v.to_owned())));
            let mut next_val = || -> Result<PathBuf> {
                let raw = match inline.clone() {
                    Some(v) => v,
                    None => args
                        .next()
                        .with_context(|| format!("missing {opt} value"))?,
                };
                ensure!(!raw.is_empty(), "empty {opt} value");
                Ok(PathBuf::from(raw))
            };
            match opt {
                "--output-dir" => output_dir = next_val()?,
                "--ndk" => ndk = Some(next_val()?),
                "--verifier-aar" => verifier_aar = Some(next_val()?),
                "--kotlin-jar" => kotlin_jar = Some(next_val()?),
                "--ohos-native" => ohos_native = Some(next_val()?),
                other if !other.starts_with('-') && platform.is_none() => {
                    target_triple(other)?;
                    platform = Some(other.to_owned());
                }
                _ => bail!("{usage}"),
            }
        }
        let platform = platform.context(usage)?;
        Ok(Some(Self {
            platform,
            output_dir,
            debug,
            ndk,
            verifier_aar,
            kotlin_jar,
            ohos_native,
        }))
    }
}

fn find_ndk_arm64_clang(ndk: &Path) -> Result<PathBuf> {
    let prebuilt = ndk.join("toolchains/llvm/prebuilt");
    let mut compilers = Vec::new();
    if prebuilt.is_dir() {
        for entry in fs::read_dir(&prebuilt)? {
            let bin = entry?.path().join("bin");
            for name in [
                "aarch64-linux-android26-clang",
                "aarch64-linux-android26-clang.cmd",
            ] {
                let candidate = bin.join(name);
                if candidate.is_file() {
                    compilers.push(std::path::absolute(candidate)?);
                    break;
                }
            }
        }
    }
    ensure!(
        compilers.len() == 1,
        "Expected one ARM64 compiler in the NDK."
    );
    Ok(compilers.remove(0))
}

fn configure_harmony_toolchain(
    env_map: &mut EnvMap,
    ohos_native: Option<&Path>,
    work: &Path,
) -> Result<PathBuf> {
    let sdk =
        ohos_native.context("Harmony requires an existing OHOS native SDK via --ohos-native.")?;
    let clang_bin = sdk
        .join("llvm/bin")
        .join(format!("clang{}", env::consts::EXE_SUFFIX));
    ensure!(
        clang_bin.is_file(),
        "Harmony requires an existing OHOS native SDK via --ohos-native."
    );
    let sdk_abs = resolve_abs(sdk)?;
    let joined_path = env::join_paths(
        std::iter::once(sdk_abs.join("build-tools/cmake/bin")).chain(env::split_paths(
            env_map.get("PATH").map(String::as_str).unwrap_or_default(),
        )),
    )?
    .into_string()
    .map_err(|_| anyhow::anyhow!("non-UTF-8 PATH"))?;
    env_map.insert("PATH".into(), joined_path);

    fs::create_dir_all(work)?;
    let compiler = work.join("ohos-clang");
    let clang_str = clean_display(
        &sdk_abs
            .join("llvm/bin")
            .join(format!("clang{}", env::consts::EXE_SUFFIX)),
    )?;
    let sysroot_str = clean_display(&sdk_abs.join("sysroot"))?;
    let wrapper = format!(
        "#!/bin/sh\nexec {} --target=aarch64-linux-ohos --sysroot={} \"$@\"\n",
        shell_quote(&clang_str),
        shell_quote(&sysroot_str)
    );
    fs::write(&compiler, wrapper)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&compiler, fs::Permissions::from_mode(0o755))?;
    }
    let compiler_str = clean_display(&compiler)?;
    let ar_str = clean_display(
        &sdk_abs
            .join("llvm/bin")
            .join(format!("llvm-ar{}", env::consts::EXE_SUFFIX)),
    )?;
    env_map.insert("CC_aarch64_unknown_linux_ohos".into(), compiler_str.clone());
    env_map.insert("AR_aarch64_unknown_linux_ohos".into(), ar_str);
    env_map.insert(
        "CARGO_TARGET_AARCH64_UNKNOWN_LINUX_OHOS_LINKER".into(),
        compiler_str,
    );
    Ok(compiler)
}

fn configure_android_toolchain(
    env_map: &mut EnvMap,
    manifest: &Path,
    ndk: Option<&Path>,
    verifier_aar: Option<&Path>,
    kotlin_jar: Option<&Path>,
) -> Result<(PathBuf, PathBuf, PathBuf)> {
    let (Some(ndk), Some(verifier), Some(kotlin)) = (ndk, verifier_aar, kotlin_jar) else {
        bail!(
            "Android requires --ndk, --verifier-aar and --kotlin-jar, or their documented environment variables."
        );
    };
    build_dependencies::verify_with_manifest(manifest, "android-platform-verifier", verifier)?;
    ensure!(
        kotlin.is_file(),
        "Missing Kotlin stdlib JAR: {}",
        kotlin.display()
    );
    let cc = find_ndk_arm64_clang(ndk)?;
    let ar = cc
        .parent()
        .context("missing compiler parent")?
        .join(format!("llvm-ar{}", env::consts::EXE_SUFFIX));
    let cc_str = cc.to_string_lossy().into_owned();
    env_map.insert("CC_aarch64_linux_android".into(), cc_str.clone());
    env_map.insert(
        "AR_aarch64_linux_android".into(),
        ar.to_string_lossy().into_owned(),
    );
    env_map.insert("CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER".into(), cc_str);
    Ok((cc, verifier.to_owned(), kotlin.to_owned()))
}

fn current_env_map() -> EnvMap {
    let mut map = EnvMap::new();
    for (k, v) in env::vars_os() {
        if let (Ok(k), Ok(v)) = (k.into_string(), v.into_string()) {
            map.insert(k, v);
        }
    }
    map
}

fn main() -> Result<()> {
    let root = repo_root();
    let raw_env = current_env_map();
    let Some(options) = CliOptions::parse(&root, &raw_env, env::args().skip(1))? else {
        return Ok(());
    };
    let target = target_triple(&options.platform)?;
    let out = resolve_abs(&options.output_dir)?;
    let work = raw_env
        .get("BRIDGE_MOBILE_CLOUD_WORK")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join(".tmp/mobile-cloud-build"));
    let work = resolve_abs(&work)?;
    let home = env::home_dir().context("home directory required")?;
    let mut env_map =
        prepare_build_environment(&raw_env, &home, &root, &work, target, rustc_target_libdir)?;

    if options.platform == "harmony" {
        configure_harmony_toolchain(&mut env_map, options.ohos_native.as_deref(), &work)?;
    }
    let android_inputs = if options.platform == "android" {
        Some(configure_android_toolchain(
            &mut env_map,
            &build_dependencies::manifest_path(),
            options.ndk.as_deref(),
            options.verifier_aar.as_deref(),
            options.kotlin_jar.as_deref(),
        )?)
    } else {
        None
    };

    fs::create_dir_all(&work)?;
    let crate_dir = root.join("mobile/shared/cloud");
    let cargo_bin = which_in_path("cargo", env_map.get("PATH").map(String::as_str))
        .unwrap_or_else(|| PathBuf::from("cargo"));
    let mut cargo = Command::new(cargo_bin);
    cargo.current_dir(&root).env_clear().envs(&env_map);
    cargo.args(["build", "--locked"]);
    if !options.debug {
        cargo.arg("--release");
    }
    cargo
        .arg("--manifest-path")
        .arg(crate_dir.join("Cargo.toml"))
        .args(["--target", target]);
    let status = cargo.status().context("failed to run cargo build")?;
    ensure!(status.success(), "cargo build failed with {status}");

    let profile_dir = if options.debug { "debug" } else { "release" };
    let native = PathBuf::from(&env_map["CARGO_TARGET_DIR"])
        .join(target)
        .join(profile_dir);

    if let Some((cc, verifier_aar, kotlin_jar)) = android_inputs {
        let libs = out.join("android-libs");
        let arm = libs.join("arm64-v8a");
        fs::create_dir_all(&arm)?;
        fs::copy(native.join("libcmb_cloud.so"), arm.join("libcmb_cloud.so"))?;

        let mut clang = Command::new(&cc);
        clang.args(["-shared", "-fPIC"]);
        if !options.debug {
            clang.args(["-O2", "-Wl,-s"]);
        }
        clang
            .args([
                "-Wl,-z,max-page-size=16384",
                "-Wl,-soname,libcmb_cloud_android.so",
            ])
            .arg(crate_dir.join("android/native.c"))
            .arg(format!("-L{}", arm.display()))
            .arg("-lcmb_cloud")
            .arg("-o")
            .arg(arm.join("libcmb_cloud_android.so"));
        let status = clang.status().context("failed to compile native.c")?;
        ensure!(
            status.success(),
            "Android JNI wrapper build failed: {status}"
        );

        let classes_jar = mobile_zip::read_zip_member(&verifier_aar, "classes.jar")?;
        fs::write(libs.join("verifier.jar"), classes_jar)?;
        fs::copy(kotlin_jar, libs.join("kotlin-stdlib.jar"))?;
        println!("{}", libs.display());
    } else {
        let destination = out.join(target);
        fs::create_dir_all(&destination)?;
        let lib_out = destination.join("libcmb_cloud.a");
        fs::copy(native.join("libcmb_cloud.a"), &lib_out)?;
        println!("{}", lib_out.display());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use sha2::{Digest, Sha256};

    fn fixture_temp() -> Result<tempfile::TempDir> {
        let base = repo_root().join(".tmp");
        fs::create_dir_all(&base)?;
        Ok(tempfile::Builder::new()
            .prefix("mobile-cloud-proto-test-")
            .tempdir_in(base)?)
    }

    #[test]
    fn enforces_installed_target_sysroot_and_private_remap_flags() -> Result<()> {
        let tmp = fixture_temp()?;
        let root = tmp.path().join("repo");
        let home = tmp.path().join("home");
        let work = tmp.path().join("work");
        let target_lib = tmp.path().join("rustlib/aarch64-apple-ios/lib");
        fs::create_dir_all(&root)?;
        fs::create_dir_all(&home)?;
        fs::create_dir_all(&target_lib)?;

        let fake_bin = tmp.path().join("bin");
        fs::create_dir_all(&fake_bin)?;
        let fake_cargo = fake_bin.join(format!("cargo{}", env::consts::EXE_SUFFIX));
        fs::write(&fake_cargo, b"stub")?;

        let mut input = EnvMap::new();
        input.insert("PATH".into(), fake_bin.to_string_lossy().into_owned());

        let env_ios =
            prepare_build_environment(&input, &home, &root, &work, "aarch64-apple-ios", |_, _| {
                Ok(target_lib.clone())
            })?;
        assert_eq!(env_ios["IPHONEOS_DEPLOYMENT_TARGET"], "15.0");
        assert!(env_ios["CARGO_ENCODED_RUSTFLAGS"].contains("=/bridge/source"));
        assert!(!env_ios.contains_key("RUSTFLAGS"));

        let missing =
            prepare_build_environment(&input, &home, &root, &work, "aarch64-apple-ios", |_, _| {
                Ok(tmp.path().join("missing-target-libdir"))
            });
        assert!(
            missing
                .unwrap_err()
                .to_string()
                .contains("Rust target is not installed")
        );

        let ohos_sysroot = tmp.path().join("ohos-sysroot");
        fs::create_dir_all(ohos_sysroot.join("lib/rustlib/aarch64-unknown-linux-ohos/lib"))?;
        input.insert(
            "CMB_CLOUD_RUST_SYSROOT".into(),
            ohos_sysroot.to_string_lossy().into_owned(),
        );
        let env_ohos = prepare_build_environment(
            &input,
            &home,
            &root,
            &work,
            "aarch64-unknown-linux-ohos",
            |_, _| Ok(tmp.path().join("unused-default")),
        )?;
        assert!(env_ohos["CARGO_ENCODED_RUSTFLAGS"].contains("--sysroot="));
        Ok(())
    }

    #[test]
    fn harmony_and_android_toolchains_validate_sdk_and_verifier_checksum() -> Result<()> {
        let tmp = fixture_temp()?;
        let mut env_map = EnvMap::new();
        assert!(configure_harmony_toolchain(&mut env_map, None, tmp.path()).is_err());

        let ohos_sdk = tmp.path().join("ohos-native");
        fs::create_dir_all(ohos_sdk.join("llvm/bin"))?;
        fs::create_dir_all(ohos_sdk.join("sysroot"))?;
        fs::write(
            ohos_sdk
                .join("llvm/bin")
                .join(format!("clang{}", env::consts::EXE_SUFFIX)),
            b"clang",
        )?;
        let wrapper =
            configure_harmony_toolchain(&mut env_map, Some(&ohos_sdk), &tmp.path().join("work"))?;
        let script = fs::read_to_string(&wrapper)?;
        assert!(script.contains("--target=aarch64-linux-ohos"));
        assert!(script.contains("--sysroot="));
        assert_eq!(
            env_map["CARGO_TARGET_AARCH64_UNKNOWN_LINUX_OHOS_LINKER"],
            clean_display(&wrapper)?
        );

        let aar_stage = tmp.path().join("aar-stage");
        fs::create_dir_all(&aar_stage)?;
        fs::write(aar_stage.join("classes.jar"), b"fake-verifier-classes")?;
        let aar = tmp.path().join("verifier.aar");
        mobile_zip::create_zip_from_root(&aar_stage, &["classes.jar".into()], &aar)?;
        let aar_sha = hex::encode(Sha256::digest(fs::read(&aar)?));

        let manifest = tmp.path().join("deps.json");
        fs::write(
            &manifest,
            json!({
                "android-platform-verifier": {
                    "sha256": aar_sha
                }
            })
            .to_string(),
        )?;
        let kotlin = tmp.path().join("kotlin-stdlib.jar");
        fs::write(&kotlin, b"kotlin")?;

        let ndk = tmp.path().join("ndk");
        let ndk_bin = ndk.join("toolchains/llvm/prebuilt/linux-x86_64/bin");
        fs::create_dir_all(&ndk_bin)?;
        let clang = ndk_bin.join("aarch64-linux-android26-clang");
        fs::write(&clang, b"clang")?;

        let mut android_env = EnvMap::new();
        let (resolved_cc, _, _) = configure_android_toolchain(
            &mut android_env,
            &manifest,
            Some(&ndk),
            Some(&aar),
            Some(&kotlin),
        )?;
        assert_eq!(resolved_cc, std::path::absolute(&clang)?);
        assert_eq!(
            mobile_zip::read_zip_member(&aar, "classes.jar")?,
            b"fake-verifier-classes"
        );

        fs::write(&aar, b"tampered")?;
        let err = configure_android_toolchain(
            &mut android_env,
            &manifest,
            Some(&ndk),
            Some(&aar),
            Some(&kotlin),
        )
        .unwrap_err();
        assert!(err.to_string().contains("checksum mismatch"));
        Ok(())
    }
}
