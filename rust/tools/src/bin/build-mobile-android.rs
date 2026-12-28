//! Build an APK with an existing signing key and project-local JDK/SDK.
#[allow(dead_code)]
#[path = "build_dependencies.rs"]
mod build_dependencies;
#[allow(dead_code)]
#[path = "android_checks/common.rs"]
mod common;
#[allow(dead_code)]
#[path = "mobile_zip/mod.rs"]
mod mobile_zip;
#[allow(dead_code)]
#[path = "build-offline-shell.rs"]
mod offline_shell;

use anyhow::{Context, Result, bail, ensure};
use common::{find_jdk, first, run, sdk_bin};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

const ASSET_JS_DIRS: &[&str] = &[
    "mobile/shared/web",
    "mobile/android/assets",
    "web/client-icons",
];
const CLIENT_ICON_PROVIDERS: &[&str] = &["codex", "claude", "deepseek", "zcode", "antigravity"];
const REQUIRED_CLOUD_INPUTS: &[&str] = &[
    "arm64-v8a/libcmb_cloud.so",
    "arm64-v8a/libcmb_cloud_android.so",
    "verifier.jar",
    "kotlin-stdlib.jar",
];

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn resolve_abs(path: &Path) -> Result<PathBuf> {
    if path.try_exists()? {
        Ok(fs::canonicalize(path)?)
    } else {
        Ok(std::path::absolute(path)?)
    }
}

#[derive(Debug)]
struct Options {
    output_dir: PathBuf,
    keystore: PathBuf,
    store_pass_env: String,
    isolated_preview: bool,
    cloud_libs: PathBuf,
    work_dir: PathBuf,
}

impl Options {
    fn parse(root: &Path, mut args: impl Iterator<Item = String>) -> Result<Option<Self>> {
        let usage = "Usage: build-mobile-android --keystore PATH --cloud-libs PATH [--output-dir PATH] [--store-pass-env NAME] [--isolated-preview] [--work-dir PATH]";
        let mut output_dir = root.join("dist/mobile-preview");
        let mut keystore = None;
        let mut store_pass_env = "CMB_ANDROID_STORE_PASSWORD".to_owned();
        let mut isolated_preview = false;
        let mut cloud_libs = None;
        let mut work_dir = root.join(".tmp/mobile-preview/android-build");

        while let Some(arg) = args.next() {
            if matches!(arg.as_str(), "-h" | "--help") {
                println!("{usage}");
                return Ok(None);
            }
            if arg == "--isolated-preview" {
                isolated_preview = true;
                continue;
            }
            let (opt, inline) = arg
                .split_once('=')
                .map_or((arg.as_str(), None), |(k, v)| (k, Some(v.to_owned())));
            let mut next_val = || -> Result<String> {
                let val = match inline.clone() {
                    Some(v) => v,
                    None => args
                        .next()
                        .with_context(|| format!("missing {opt} value"))?,
                };
                ensure!(!val.is_empty(), "empty {opt} value");
                Ok(val)
            };
            match opt {
                "--output-dir" => output_dir = PathBuf::from(next_val()?),
                "--keystore" => keystore = Some(PathBuf::from(next_val()?)),
                "--store-pass-env" => store_pass_env = next_val()?,
                "--cloud-libs" => cloud_libs = Some(PathBuf::from(next_val()?)),
                "--work-dir" => work_dir = PathBuf::from(next_val()?),
                _ => bail!("{usage}"),
            }
        }
        Ok(Some(Self {
            output_dir,
            keystore: keystore.context("--keystore is required")?,
            store_pass_env,
            isolated_preview,
            cloud_libs: cloud_libs.context("--cloud-libs is required")?,
            work_dir,
        }))
    }
}

fn validate_signing_and_cloud(
    keystore: &Path,
    store_pass_env: &str,
    pass_present: bool,
    cloud_libs: &Path,
) -> Result<()> {
    ensure!(
        keystore.is_file(),
        "Signing keystore not found; an existing key is required. No replacement key will be generated."
    );
    ensure!(
        pass_present,
        "Set the keystore password in the selected environment variable ({store_pass_env})."
    );
    for name in REQUIRED_CLOUD_INPUTS {
        let candidate = cloud_libs.join(name);
        ensure!(
            candidate.is_file(),
            "Missing prepared cloud input: {}",
            candidate.display()
        );
    }
    Ok(())
}

fn render_manifest(source_manifest: &str, isolated_preview: bool) -> String {
    if isolated_preview {
        source_manifest
            .replace(
                "io.github.try2love.codexbridge.preview",
                "io.github.try2love.codexbridge.previewchannel",
            )
            .replace("android:label=\"Codex Bridge\"", "android:label=\"Bridge\"")
    } else {
        source_manifest.to_owned()
    }
}

fn stage_apk_payload(
    root: &Path,
    cloud: &Path,
    dex_dir: &Path,
    shell_dir: &Path,
    stage: &Path,
) -> Result<()> {
    if stage.exists() {
        fs::remove_dir_all(stage)?;
    }
    let assets_out = stage.join("assets");
    let arm_out = stage.join("lib/arm64-v8a");
    fs::create_dir_all(&assets_out)?;
    fs::create_dir_all(&arm_out)?;

    fs::write(assets_out.join("cmb-cloud.enabled"), b"v2")?;
    for name in ["libcmb_cloud.so", "libcmb_cloud_android.so"] {
        fs::copy(cloud.join("arm64-v8a").join(name), arm_out.join(name))?;
    }
    fs::copy(
        root.join("mobile/shared/cloud/LICENSE.upstream"),
        assets_out.join("Bridge-Mobile-LICENSE.txt"),
    )?;
    fs::copy(
        root.join("native/bridge-vnt/vendor/vnt-core/LICENSE"),
        assets_out.join("VNT-Apache-2.0.txt"),
    )?;

    for entry in fs::read_dir(dex_dir)? {
        let path = entry?.path();
        if path.is_file() && path.extension().and_then(|e| e.to_str()) == Some("dex") {
            fs::copy(&path, stage.join(path.file_name().unwrap()))?;
        }
    }

    for dir in ASSET_JS_DIRS {
        let folder = root.join(dir);
        if folder.is_dir() {
            for entry in fs::read_dir(&folder)? {
                let path = entry?.path();
                if path.is_file() && path.extension().and_then(|e| e.to_str()) == Some("js") {
                    fs::copy(&path, assets_out.join(path.file_name().unwrap()))?;
                }
            }
        }
    }

    for file in mobile_zip::collect_files_sorted(shell_dir)? {
        let rel = file.strip_prefix(shell_dir)?;
        let dest = assets_out.join("offline-shell").join(rel);
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::copy(&file, dest)?;
    }

    for provider in CLIENT_ICON_PROVIDERS {
        let icon = format!("{provider}.png");
        fs::copy(
            root.join("web/client-icons").join(&icon),
            assets_out.join(&icon),
        )?;
    }
    for name in ["LICENSE", "NOTICE"] {
        fs::copy(root.join(name), assets_out.join(name))?;
    }
    fs::copy(root.join("mobile/NOTICE.md"), assets_out.join("NOTICE.md"))?;
    fs::copy(
        root.join("mobile/licenses/ZXing-LICENSE.txt"),
        assets_out.join("ZXing-LICENSE.txt"),
    )?;
    Ok(())
}

fn collect_ext_sorted(base: &Path, ext: &str) -> Result<Vec<PathBuf>> {
    let all = mobile_zip::collect_files_sorted(base)?;
    Ok(all
        .into_iter()
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some(ext))
        .collect())
}

fn main() -> Result<()> {
    let root = repo_root();
    let Some(options) = Options::parse(&root, env::args().skip(1))? else {
        return Ok(());
    };
    let key = resolve_abs(&options.keystore)?;
    let cloud = resolve_abs(&options.cloud_libs)?;
    let pass_present = env::var_os(&options.store_pass_env).is_some_and(|v| !v.is_empty());
    validate_signing_and_cloud(&key, &options.store_pass_env, pass_present, &cloud)?;

    let mut tools = root.join(".local/tools/mobile");
    if !tools.is_dir() {
        tools = root.join(".tmp/mobile-tools");
    }
    let jdk =
        find_jdk(&tools.join("jdk")).context("An existing project-local JDK 17 is required.")?;
    let jdk_bin = jdk.join("bin");
    let sdk = tools.join("sdk");
    let build_tools = ["aapt2", "aapt2.exe", "aapt2.bat", "aapt2.cmd"]
        .into_iter()
        .find_map(|n| first(&sdk.join("build-tools"), n).ok())
        .context("Missing aapt2 in sdk/build-tools")?
        .parent()
        .unwrap()
        .to_owned();
    let android_jar = first(&sdk.join("platforms"), "android.jar")?;
    let zxing = tools.join("zxing-core-3.5.3.jar");
    build_dependencies::verify_with_manifest(
        &build_dependencies::manifest_path(),
        "android-zxing",
        &zxing,
    )?;

    let work = resolve_abs(&options.work_dir)?;
    fs::create_dir_all(&work)?;
    for name in ["gen", "classes", "dex", "stage"] {
        let folder = work.join(name);
        if folder.exists() {
            fs::remove_dir_all(&folder)?;
        }
        fs::create_dir_all(&folder)?;
    }

    let path_env = env::join_paths(
        std::iter::once(jdk_bin.clone())
            .chain(env::split_paths(&env::var_os("PATH").unwrap_or_default())),
    )?;
    let tool = |program: PathBuf| {
        let mut cmd = Command::new(program);
        cmd.current_dir(&root)
            .env("JAVA_HOME", &jdk)
            .env("PATH", &path_env);
        cmd
    };

    let source = root.join("mobile/android");
    let manifest_path = if options.isolated_preview {
        let rendered = render_manifest(
            &fs::read_to_string(source.join("AndroidManifest.xml"))?,
            true,
        );
        let out_manifest = work.join("AndroidManifest.xml");
        fs::write(&out_manifest, rendered)?;
        out_manifest
    } else {
        source.join("AndroidManifest.xml")
    };

    let resources_zip = work.join("resources.zip");
    run(tool(sdk_bin(&build_tools, "aapt2"))
        .args(["compile", "--dir"])
        .arg(source.join("res"))
        .arg("-o")
        .arg(&resources_zip))?;

    let base_apk = work.join("base.apk");
    run(tool(sdk_bin(&build_tools, "aapt2"))
        .args(["link", "-I"])
        .arg(&android_jar)
        .arg("--manifest")
        .arg(&manifest_path)
        .arg("--java")
        .arg(work.join("gen"))
        .arg("-o")
        .arg(&base_apk)
        .arg(&resources_zip))?;

    let mut java_files = collect_ext_sorted(&source.join("src"), "java")?;
    java_files.extend(collect_ext_sorted(&work.join("gen"), "java")?);
    run(tool(sdk_bin(&jdk_bin, "javac"))
        .args([
            "-g:none",
            "-encoding",
            "UTF-8",
            "--release",
            "8",
            "-classpath",
        ])
        .arg(env::join_paths([&android_jar, &zxing])?)
        .arg("-d")
        .arg(work.join("classes"))
        .args(&java_files))?;

    let classes = collect_ext_sorted(&work.join("classes"), "class")?;
    run(tool(sdk_bin(&jdk_bin, "java"))
        .arg("-cp")
        .arg(build_tools.join("lib/d8.jar"))
        .arg("com.android.tools.r8.R8")
        .args(["--release", "--lib"])
        .arg(&android_jar)
        .args(["--min-api", "26", "--pg-conf"])
        .arg(root.join("mobile/shared/cloud/android/shrink.pro"))
        .arg("--output")
        .arg(work.join("dex"))
        .args(&classes)
        .arg(&zxing)
        .arg(cloud.join("verifier.jar"))
        .arg(cloud.join("kotlin-stdlib.jar")))?;

    let unsigned_apk = work.join("unsigned.apk");
    fs::copy(&base_apk, &unsigned_apk)?;

    let shell = work.join("offline-shell");
    if shell.exists() {
        fs::remove_dir_all(&shell)?;
    }
    offline_shell::build(&root.join("web"), &shell)?;

    let stage = work.join("stage");
    stage_apk_payload(&root, &cloud, &work.join("dex"), &shell, &stage)?;

    // jar uf (deflated, without JAR manifest M) appends/compresses staged dex, libs, and assets.
    run(tool(sdk_bin(&jdk_bin, "jar"))
        .arg("uMf")
        .arg(&unsigned_apk)
        .arg("-C")
        .arg(&stage)
        .arg("."))?;

    let aligned_apk = work.join("aligned.apk");
    run(tool(sdk_bin(&build_tools, "zipalign"))
        .args(["-f", "4"])
        .arg(&unsigned_apk)
        .arg(&aligned_apk))?;

    let out = resolve_abs(&options.output_dir)?;
    fs::create_dir_all(&out)?;
    let pkg: Value = serde_json::from_slice(&fs::read(root.join("package.json"))?)?;
    let version = pkg["version"]
        .as_str()
        .context("missing version in package.json")?;
    let apk = out.join(format!("Codex-Mobile-Bridge-{version}-Android.apk"));

    run(tool(sdk_bin(&build_tools, "apksigner"))
        .args(["sign", "--ks"])
        .arg(&key)
        .arg("--ks-pass")
        .arg(format!("env:{}", options.store_pass_env))
        .arg("--out")
        .arg(&apk)
        .arg(&aligned_apk))?;
    run(tool(sdk_bin(&build_tools, "apksigner"))
        .args(["verify", "--verbose"])
        .arg(&apk))?;

    let digest = hex::encode(Sha256::digest(fs::read(&apk)?));
    println!("{}", apk.display());
    println!("SHA-256 {digest}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture_temp() -> Result<tempfile::TempDir> {
        let base = repo_root().join(".tmp");
        fs::create_dir_all(&base)?;
        Ok(tempfile::Builder::new()
            .prefix("android-build-test-")
            .tempdir_in(base)?)
    }

    #[test]
    fn refuses_missing_keystore_password_or_cloud_inputs() -> Result<()> {
        let tmp = fixture_temp()?;
        let ks = tmp.path().join("release.p12");
        let cloud = tmp.path().join("android-libs");
        assert!(
            validate_signing_and_cloud(&ks, "CMB_ANDROID_STORE_PASSWORD", true, &cloud)
                .unwrap_err()
                .to_string()
                .contains("Signing keystore not found")
        );
        fs::write(&ks, b"keystore")?;
        assert!(
            validate_signing_and_cloud(&ks, "CMB_ANDROID_STORE_PASSWORD", false, &cloud)
                .unwrap_err()
                .to_string()
                .contains("Set the keystore password")
        );
        assert!(
            validate_signing_and_cloud(&ks, "CMB_ANDROID_STORE_PASSWORD", true, &cloud)
                .unwrap_err()
                .to_string()
                .contains("Missing prepared cloud input")
        );
        fs::create_dir_all(cloud.join("arm64-v8a"))?;
        for rel in REQUIRED_CLOUD_INPUTS {
            fs::write(cloud.join(rel), b"fixture")?;
        }
        validate_signing_and_cloud(&ks, "CMB_ANDROID_STORE_PASSWORD", true, &cloud)?;
        Ok(())
    }

    #[test]
    fn isolated_preview_rewrites_package_and_label_and_stages_expected_assets() -> Result<()> {
        let root = repo_root();
        let manifest = fs::read_to_string(root.join("mobile/android/AndroidManifest.xml"))?;
        let isolated = render_manifest(&manifest, true);
        assert!(isolated.contains("io.github.try2love.codexbridge.previewchannel"));
        assert!(isolated.contains("android:label=\"Bridge\""));
        assert_eq!(render_manifest(&manifest, false), manifest);

        let tmp = fixture_temp()?;
        let cloud = tmp.path().join("cloud");
        fs::create_dir_all(cloud.join("arm64-v8a"))?;
        for rel in REQUIRED_CLOUD_INPUTS {
            fs::write(cloud.join(rel), b"native")?;
        }
        let dex = tmp.path().join("dex");
        fs::create_dir_all(&dex)?;
        fs::write(dex.join("classes.dex"), b"dex")?;
        let shell = tmp.path().join("shell");
        fs::create_dir_all(&shell)?;
        fs::write(
            shell.join("index.html"),
            b"<html data-bridge-offline></html>",
        )?;
        fs::write(shell.join("manifest.json"), b"{}")?;

        let stage = tmp.path().join("stage");
        stage_apk_payload(&root, &cloud, &dex, &shell, &stage)?;
        assert_eq!(fs::read(stage.join("assets/cmb-cloud.enabled"))?, b"v2");
        assert!(stage.join("lib/arm64-v8a/libcmb_cloud.so").is_file());
        assert!(
            stage
                .join("lib/arm64-v8a/libcmb_cloud_android.so")
                .is_file()
        );
        assert!(stage.join("classes.dex").is_file());
        assert!(stage.join("assets/mobile-session.js").is_file());
        assert!(stage.join("assets/mobile-offline.js").is_file());
        assert!(stage.join("assets/offline-shell/index.html").is_file());
        for provider in CLIENT_ICON_PROVIDERS {
            assert!(
                stage
                    .join("assets")
                    .join(format!("{provider}.png"))
                    .is_file()
            );
        }
        for notice in [
            "LICENSE",
            "NOTICE",
            "NOTICE.md",
            "Bridge-Mobile-LICENSE.txt",
            "VNT-Apache-2.0.txt",
            "ZXing-LICENSE.txt",
        ] {
            assert!(stage.join("assets").join(notice).is_file(), "{notice}");
        }
        Ok(())
    }
}
