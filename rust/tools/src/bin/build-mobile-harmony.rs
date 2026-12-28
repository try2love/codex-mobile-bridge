//! Build an unsigned HarmonyOS HAP and tracked source ZIP with an existing SDK.
#[allow(dead_code)]
#[path = "mobile_zip/mod.rs"]
mod mobile_zip;
#[allow(dead_code)]
#[path = "prepare-harmony.rs"]
mod prepare_harmony;

use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

pub const SOURCE_PATHS: &[&str] = &[
    "mobile/harmony",
    "mobile/android/res",
    "mobile/android/src/io/github/try2love/codexbridge/MobileStrings.java",
    "mobile/shared/web",
    "mobile/shared/cloud",
    "native/bridge-vnt",
    "web",
    "package.json",
    "Cargo.toml",
    "Cargo.lock",
    "rust/tools/Cargo.toml",
    "rust/tools/src/lib.rs",
    "rust/tools/src/browser_fixtures/mod.rs",
    "rust/tools/src/browser_fixtures/http_common.rs",
    "rust/tools/src/web_assets.rs",
    "rust/web-assets/renderers.rs",
    "rust/tools/src/bin/mobile_zip/mod.rs",
    "rust/tools/src/bin/build_dependencies.rs",
    "rust/tools/src/bin/native_build_paths.rs",
    "rust/tools/src/bin/build-offline-shell.rs",
    "rust/tools/src/bin/prepare-harmony.rs",
    "rust/tools/src/bin/harmony_native_ui/mod.rs",
    "rust/tools/src/bin/build-mobile-cloud-prototype.rs",
    "rust/tools/src/bin/build-mobile-harmony.rs",
    "scripts/build-dependencies.json",
    "mobile/NOTICE.md",
    "mobile/licenses",
    "LICENSE",
    "NOTICE",
];

pub const REQUIRED_SOURCES: &[&str] = &[
    "rust/web-assets/renderers.rs",
    "mobile/android/res/values/colors.xml",
    "mobile/android/res/values-night/colors.xml",
    "mobile/android/src/io/github/try2love/codexbridge/MobileStrings.java",
    "mobile/harmony/entry/src/main/ets/components/PhoneUi.ets",
    "mobile/harmony/entry/src/main/resources/rawfile/native-en.json",
    "mobile/harmony/AppScope/app.json5",
    "mobile/harmony/build-profile.json5",
    "Cargo.toml",
    "Cargo.lock",
    "rust/tools/Cargo.toml",
    "rust/tools/src/lib.rs",
    "rust/tools/src/browser_fixtures/mod.rs",
    "rust/tools/src/browser_fixtures/http_common.rs",
    "rust/tools/src/web_assets.rs",
    "rust/tools/src/bin/mobile_zip/mod.rs",
    "rust/tools/src/bin/build_dependencies.rs",
    "scripts/build-dependencies.json",
    "mobile/harmony/entry/src/main/module.json5",
    "mobile/harmony/README.md",
    "mobile/harmony/INSTALL.md",
    "rust/tools/src/bin/build-mobile-harmony.rs",
    "rust/tools/src/bin/prepare-harmony.rs",
    "rust/tools/src/bin/harmony_native_ui/mod.rs",
    "rust/tools/src/bin/build-offline-shell.rs",
    "mobile/shared/web/mobile-offline.js",
    "web/assets.json",
    "package.json",
    "LICENSE",
    "mobile/harmony/entry/src/main/cpp/bridge_cloud.cpp",
    "mobile/harmony/entry/src/main/cpp/CMakeLists.txt",
    "mobile/harmony/entry/src/main/cpp/exports.map",
    "mobile/shared/cloud/Cargo.toml",
    "mobile/shared/cloud/Cargo.lock",
    "mobile/shared/cloud/build.rs",
    "mobile/shared/cloud/src/lib.rs",
    "mobile/shared/cloud/src/sealed_vault.rs",
    "mobile/shared/cloud/LICENSE.upstream",
    "rust/tools/src/bin/build-mobile-cloud-prototype.rs",
    "rust/tools/src/bin/native_build_paths.rs",
    "native/bridge-vnt/Cargo.toml",
    "native/bridge-vnt/src/lib.rs",
    "native/bridge-vnt/vendor/vnt-core/LICENSE",
    "native/bridge-vnt/upstream.json",
];

const FORBIDDEN_DIRS: &[&str] = &[".idea", ".hvigor", "oh_modules", "build", "signing"];
const FORBIDDEN_EXTS: &[&str] = &["p12", "pfx", "pem", "jks", "keystore", "p7b", "cer", "hap"];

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

fn git_ls_files(root: &Path, paths: &[&str]) -> Result<Vec<String>> {
    let mut cmd = Command::new("git");
    cmd.current_dir(root)
        .args(["ls-files", "-z", "--"])
        .args(paths);
    let out = cmd.output().context("failed to run git ls-files")?;
    ensure!(
        out.status.success(),
        "git ls-files failed: {}",
        String::from_utf8_lossy(&out.stderr).trim()
    );
    let decoded = String::from_utf8(out.stdout)?;
    Ok(decoded
        .split('\0')
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect())
}

pub fn source_archive_with<F, S>(
    root: &Path,
    destination: &Path,
    list_files: F,
    is_symlink_fn: S,
) -> Result<Vec<String>>
where
    F: FnOnce(&Path, &[&str]) -> Result<Vec<String>>,
    S: Fn(&Path) -> bool,
{
    let raw = list_files(root, SOURCE_PATHS)?;
    let mut unique: BTreeSet<String> = BTreeSet::new();
    for name in raw {
        if !name.is_empty() {
            unique.insert(name);
        }
    }
    for &req in REQUIRED_SOURCES {
        ensure!(
            unique.contains(req),
            "HarmonyOS source archive is missing project resources: {req}"
        );
    }
    let root_canon = fs::canonicalize(root)?;
    let names: Vec<String> = unique.into_iter().collect();
    for name in &names {
        let file = root.join(name);
        let rel_path = Path::new(name);
        let has_forbidden_dir = rel_path.components().any(|c| {
            c.as_os_str()
                .to_str()
                .is_some_and(|part| FORBIDDEN_DIRS.contains(&part))
        });
        let has_forbidden_ext = rel_path
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase)
            .is_some_and(|ext| FORBIDDEN_EXTS.contains(&ext.as_str()));
        let is_local_props =
            rel_path.file_name().and_then(|n| n.to_str()) == Some("local.properties");
        let meta = fs::symlink_metadata(&file);
        let is_regular = meta.as_ref().is_ok_and(|m| m.is_file());
        if is_symlink_fn(&file)
            || meta.as_ref().is_ok_and(|m| m.file_type().is_symlink())
            || !is_regular
            || has_forbidden_dir
            || has_forbidden_ext
            || is_local_props
        {
            bail!("HarmonyOS source archive only accepts regular tracked source files: {name}");
        }
        let file_canon = fs::canonicalize(&file)?;
        ensure!(
            file_canon.starts_with(&root_canon),
            "HarmonyOS source archive only accepts regular tracked source files: {name}"
        );
    }
    mobile_zip::create_zip_from_root(root, &names, destination)?;
    mobile_zip::test_zip_integrity(destination)?;
    Ok(names)
}

pub fn source_archive(root: &Path, destination: &Path) -> Result<Vec<String>> {
    source_archive_with(root, destination, git_ls_files, |p| p.is_symlink())
}

pub fn verify_hap(file: &Path, metadata: &Value, generated: &Path) -> Result<()> {
    mobile_zip::test_zip_integrity(file).context("Invalid HarmonyOS HAP.")?;
    let members: BTreeSet<String> = mobile_zip::list_zip_members(file)?.into_iter().collect();

    let module_bytes = mobile_zip::read_zip_member(file, "module.json")
        .context("Invalid HarmonyOS HAP: missing module.json")?;
    let module_json: Value = serde_json::from_slice(&module_bytes)?;
    let app = &module_json["app"];
    for key in ["bundleName", "versionName", "versionCode"] {
        if app.get(key) != metadata.get(key) {
            bail!("HarmonyOS package identity/version mismatch.");
        }
    }

    let entry_abc = mobile_zip::read_zip_member(file, "ets/modules.abc").unwrap_or_default();
    ensure!(
        !entry_abc.is_empty(),
        "HarmonyOS package has no compiled entry module."
    );

    let native = "libs/arm64-v8a/libbridge_cloud.so";
    if !members.contains(native) {
        bail!("HarmonyOS package has no native cloud library.");
    }
    let native_bytes = mobile_zip::read_zip_member(file, native)?;
    ensure!(
        native_bytes.starts_with(b"\x7fELF"),
        "HarmonyOS package has no native cloud library."
    );

    for source in mobile_zip::collect_files_sorted(generated)? {
        let rel = source
            .strip_prefix(generated)?
            .to_string_lossy()
            .replace('\\', "/");
        let zip_key = format!("resources/rawfile/generated/{rel}");
        let archived = mobile_zip::read_zip_member(file, &zip_key)
            .map_err(|_| anyhow::anyhow!("HarmonyOS package resources do not match the source."))?;
        if archived != fs::read(&source)? {
            bail!("HarmonyOS package resources do not match the source.");
        }
    }
    Ok(())
}

struct Options {
    source_only: bool,
    cloud_library: Option<PathBuf>,
    output_dir: PathBuf,
    tools: PathBuf,
    work_dir: PathBuf,
}

impl Options {
    fn parse(root: &Path, mut args: impl Iterator<Item = String>) -> Result<Option<Self>> {
        let usage = "Usage: build-mobile-harmony [--source-only] [--cloud-library PATH] [--output-dir PATH] [--tools PATH] [--work-dir PATH]";
        let mut source_only = false;
        let mut cloud_library = None;
        let mut output_dir = root.join("dist/mobile-preview");
        let mut tools = root.join(".local/tools/harmony/command-line-tools");
        let mut work_dir = root.join(".tmp/harmony-build");

        while let Some(arg) = args.next() {
            if matches!(arg.as_str(), "-h" | "--help") {
                println!("{usage}");
                return Ok(None);
            }
            if arg == "--source-only" {
                source_only = true;
                continue;
            }
            let (opt, inline) = arg
                .split_once('=')
                .map_or((arg.as_str(), None), |(k, v)| (k, Some(v.to_owned())));
            let mut next_val = || -> Result<PathBuf> {
                let v = match inline.clone() {
                    Some(v) => v,
                    None => args
                        .next()
                        .with_context(|| format!("missing {opt} value"))?,
                };
                ensure!(!v.is_empty(), "empty {opt} value");
                Ok(PathBuf::from(v))
            };
            match opt {
                "--cloud-library" => cloud_library = Some(next_val()?),
                "--output-dir" => output_dir = next_val()?,
                "--tools" => tools = next_val()?,
                "--work-dir" => work_dir = next_val()?,
                _ => bail!("{usage}"),
            }
        }
        Ok(Some(Self {
            source_only,
            cloud_library,
            output_dir,
            tools,
            work_dir,
        }))
    }
}

fn invoke_cloud_prototype(root: &Path, ohos_native: &Path, output_dir: &Path) -> Result<()> {
    let sibling = env::current_exe()?.with_file_name(format!(
        "build-mobile-cloud-prototype{}",
        env::consts::EXE_SUFFIX
    ));
    let status = if sibling.is_file() {
        Command::new(sibling)
            .current_dir(root)
            .arg("harmony")
            .arg("--ohos-native")
            .arg(ohos_native)
            .arg("--output-dir")
            .arg(output_dir)
            .status()?
    } else {
        Command::new("cargo")
            .current_dir(root)
            .args([
                "run",
                "--locked",
                "-p",
                "bridge-tools",
                "--bin",
                "build-mobile-cloud-prototype",
                "--",
                "harmony",
                "--ohos-native",
            ])
            .arg(ohos_native)
            .arg("--output-dir")
            .arg(output_dir)
            .status()?
    };
    ensure!(
        status.success(),
        "build-mobile-cloud-prototype harmony failed: {status}"
    );
    Ok(())
}

fn main() -> Result<()> {
    let root = repo_root();
    let Some(options) = Options::parse(&root, env::args().skip(1))? else {
        return Ok(());
    };
    let pkg: Value = serde_json::from_slice(&fs::read(root.join("package.json"))?)?;
    let version = pkg["version"]
        .as_str()
        .context("missing version in package.json")?;
    let app_json: Value =
        serde_json::from_slice(&fs::read(root.join("mobile/harmony/AppScope/app.json5"))?)?;
    let metadata = &app_json["app"];
    ensure!(
        metadata["versionName"].as_str() == Some(version),
        "HarmonyOS version must match package.json before building."
    );

    let output = resolve_abs(&options.output_dir)?;
    fs::create_dir_all(&output)?;
    let prefix = format!("Codex-Mobile-Bridge-{version}-HarmonyOS");
    let source_zip = output.join(format!("{prefix}-source.zip"));
    let names = source_archive(&root, &source_zip)?;
    println!("Tracked HarmonyOS source files: {}", names.len());

    if !options.source_only {
        let tools = resolve_abs(&options.tools)?;
        let work = resolve_abs(&options.work_dir)?;
        let work_posix = work.to_string_lossy().replace('\\', "/");
        ensure!(
            work_posix.is_ascii(),
            "Hvigor requires an ASCII-only --work-dir path."
        );
        ensure!(
            tools.join("bin/hvigorw").is_file() && tools.join("ohpm/bin/ohpm").is_file(),
            "Existing HarmonyOS Command Line Tools are required; no SDK is installed by this script."
        );
        ensure!(
            env::var_os("JAVA_HOME").is_some_and(|v| !v.is_empty()),
            "Set JAVA_HOME to an existing compatible JDK."
        );
        fs::create_dir_all(&work)?;

        let cloud_library = if let Some(ref existing) = options.cloud_library {
            resolve_abs(existing)?
        } else {
            let native_output = work.join("cloud-native");
            invoke_cloud_prototype(
                &root,
                &tools.join("sdk/default/openharmony/native"),
                &native_output,
            )?;
            native_output.join("aarch64-unknown-linux-ohos/libcmb_cloud.a")
        };
        ensure!(
            cloud_library.is_file(),
            "The OHOS cloud static library is missing."
        );

        let stage_temp = tempfile::Builder::new()
            .prefix("source-")
            .tempdir_in(&work)?;
        let stage = stage_temp.path();
        mobile_zip::extract_zip(&source_zip, stage)?;

        let project = stage.join("mobile/harmony");
        let profile: Value =
            serde_json::from_slice(&fs::read(project.join("build-profile.json5"))?)?;
        let signing = profile["app"]["signingConfigs"]
            .as_array()
            .context("missing signingConfigs in build-profile.json5")?;
        ensure!(
            signing.is_empty(),
            "The public HarmonyOS build must not contain signing configuration."
        );

        let generated = project.join("entry/src/main/resources/rawfile/generated");
        prepare_harmony::prepare(stage, &generated)?;

        let tools_parent = tools.parent().context("missing tools parent")?;
        fs::write(
            project.join(".ohpmrc"),
            format!(
                "cache={}\nstrict_ssl=true\n",
                tools_parent.join("ohpm-cache").display()
            ),
        )?;

        let path_env = env::join_paths(
            std::iter::once(tools.join("tool/node/bin"))
                .chain(env::split_paths(&env::var_os("PATH").unwrap_or_default())),
        )?;

        let run_harmony = |program: PathBuf, args: &[&str]| -> Result<()> {
            let status = Command::new(&program)
                .args(args)
                .current_dir(&project)
                .env("DEVECO_NODE_HOME", tools.join("tool/node"))
                .env("DEVECO_SDK_HOME", tools.join("sdk"))
                .env("PATH", &path_env)
                .env("CMB_CLOUD_LIBRARY", &cloud_library)
                .env("HVIGOR_USER_HOME", work.join("hvigor-user"))
                .env("npm_config_cache", tools_parent.join("npm-cache"))
                .status()
                .with_context(|| format!("failed to start {}", program.display()))?;
            ensure!(
                status.success(),
                "{} failed with {status}",
                program.display()
            );
            Ok(())
        };

        run_harmony(tools.join("ohpm/bin/ohpm"), &["install"])?;
        run_harmony(
            tools.join("bin/hvigorw"),
            &[
                "assembleHap",
                "--mode",
                "module",
                "-p",
                "product=default",
                "-p",
                "module=entry@default",
                "-p",
                "buildMode=release",
                "--no-daemon",
            ],
        )?;

        let hap = project.join("entry/build/default/outputs/default/entry-default-unsigned.hap");
        verify_hap(&hap, metadata, &generated)?;
        fs::copy(&hap, output.join(format!("{prefix}-unsigned.hap")))?;
    }

    let mut deliverables = Vec::new();
    for entry in fs::read_dir(&output)? {
        let path = entry?.path();
        if path.is_file()
            && path
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with(&format!("{prefix}-")))
        {
            deliverables.push(path);
        }
    }
    deliverables.sort();
    for file in deliverables {
        let digest = hex::encode(Sha256::digest(fs::read(&file)?));
        println!(
            "{} SHA-256 {digest}",
            file.file_name().unwrap().to_string_lossy()
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn test_temp() -> Result<tempfile::TempDir> {
        let base = repo_root().join(".tmp");
        fs::create_dir_all(&base)?;
        Ok(tempfile::Builder::new()
            .prefix("harmony-release-test-")
            .tempdir_in(base)?)
    }

    fn seed_sources(root: &Path) -> Result<Vec<String>> {
        for &name in REQUIRED_SOURCES {
            let file = root.join(name);
            if let Some(parent) = file.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::write(&file, "source fixture")?;
        }
        Ok(REQUIRED_SOURCES.iter().map(|s| (*s).to_owned()).collect())
    }

    fn build_hap_fixture(
        hap_path: &Path,
        app_meta: &Value,
        abc_bytes: &[u8],
        native_bytes: Option<&[u8]>,
        rawfiles: &[(&str, &[u8])],
    ) -> Result<()> {
        let stage = hap_path
            .parent()
            .unwrap()
            .join(format!("hap-stage-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(stage.join("ets"))?;
        let mut members = vec!["module.json".to_owned(), "ets/modules.abc".to_owned()];
        fs::write(
            stage.join("module.json"),
            serde_json::to_vec(&json!({ "app": app_meta }))?,
        )?;
        fs::write(stage.join("ets/modules.abc"), abc_bytes)?;
        if let Some(native) = native_bytes {
            fs::create_dir_all(stage.join("libs/arm64-v8a"))?;
            fs::write(stage.join("libs/arm64-v8a/libbridge_cloud.so"), native)?;
            members.push("libs/arm64-v8a/libbridge_cloud.so".into());
        }
        for &(rel, content) in rawfiles {
            let full_rel = format!("resources/rawfile/generated/{rel}");
            let target = stage.join(&full_rel);
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::write(target, content)?;
            members.push(full_rel);
        }
        mobile_zip::create_zip_from_root(&stage, &members, hap_path)?;
        fs::remove_dir_all(stage)?;
        Ok(())
    }

    #[test]
    fn archive_contains_rebuild_inputs_and_excludes_untracked_signing_files() -> Result<()> {
        let temp = test_temp()?;
        let root = temp.path();
        let names = seed_sources(root)?;
        fs::write(
            root.join("mobile/harmony/local-signing.p12"),
            "private fixture",
        )?;
        let archive = root.join("source.zip");
        source_archive_with(root, &archive, |_, _| Ok(names), |_| false)?;
        let members: BTreeSet<String> = mobile_zip::list_zip_members(&archive)?
            .into_iter()
            .filter(|m| !m.ends_with('/'))
            .collect();
        let expected: BTreeSet<String> = REQUIRED_SOURCES.iter().map(|s| (*s).to_owned()).collect();
        assert_eq!(members, expected);
        assert!(!members.contains("mobile/harmony/local-signing.p12"));
        Ok(())
    }

    #[test]
    fn archive_rejects_missing_inputs_and_tracked_private_build_files() -> Result<()> {
        let temp = test_temp()?;
        let root = temp.path();
        let names = seed_sources(root)?;
        for extra in [
            "mobile/harmony/local-signing.p12",
            "mobile/harmony/local.properties",
            "mobile/harmony/.hvigor/cache.json",
            "mobile/harmony/oh_modules/module.js",
        ] {
            let file = root.join(extra);
            if let Some(parent) = file.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::write(&file, "private fixture")?;
            let mut extended = names.clone();
            extended.push(extra.to_owned());
            let err = source_archive_with(
                root,
                &root.join("source.zip"),
                |_, _| Ok(extended),
                |_| false,
            )
            .unwrap_err();
            assert!(
                err.to_string().contains("regular tracked source"),
                "{extra}: {err}"
            );
        }

        let err = source_archive_with(
            root,
            &root.join("source.zip"),
            |_, _| Ok(names[1..].to_vec()),
            |_| false,
        )
        .unwrap_err();
        assert!(
            err.to_string().contains("missing project resources"),
            "{err}"
        );
        Ok(())
    }

    #[test]
    fn archive_rejects_symlinks() -> Result<()> {
        let temp = test_temp()?;
        let root = temp.path();
        let names = seed_sources(root)?;
        let err = source_archive_with(root, &root.join("source.zip"), |_, _| Ok(names), |_| true)
            .unwrap_err();
        assert!(err.to_string().contains("regular tracked source"), "{err}");
        Ok(())
    }

    #[test]
    fn hap_requires_matching_version_compiled_entry_and_generated_resources() -> Result<()> {
        let temp = test_temp()?;
        let root = temp.path();
        let metadata = json!({
            "bundleName": "fixture.app",
            "versionName": "2.2.3-preview.1",
            "versionCode": 111
        });
        let generated = root.join("generated");
        fs::create_dir_all(&generated)?;
        fs::write(generated.join("script.js"), b"shared source")?;
        let hap = root.join("test.hap");

        build_hap_fixture(
            &hap,
            &metadata,
            b"compiled",
            Some(b"\x7fELFfixture"),
            &[("script.js", b"shared source")],
        )?;
        verify_hap(&hap, &metadata, &generated)?;

        let wrong_version = json!({
            "bundleName": "fixture.app",
            "versionName": "2.2.3-preview.1",
            "versionCode": 110
        });
        build_hap_fixture(
            &hap,
            &wrong_version,
            b"compiled",
            Some(b"\x7fELFfixture"),
            &[("script.js", b"shared source")],
        )?;
        assert!(
            verify_hap(&hap, &metadata, &generated)
                .unwrap_err()
                .to_string()
                .contains("identity/version")
        );

        build_hap_fixture(
            &hap,
            &metadata,
            b"compiled",
            Some(b"\x7fELFfixture"),
            &[("script.js", b"stale")],
        )?;
        assert!(
            verify_hap(&hap, &metadata, &generated)
                .unwrap_err()
                .to_string()
                .contains("resources")
        );

        build_hap_fixture(
            &hap,
            &metadata,
            b"",
            Some(b"\x7fELFfixture"),
            &[("script.js", b"shared source")],
        )?;
        assert!(
            verify_hap(&hap, &metadata, &generated)
                .unwrap_err()
                .to_string()
                .contains("compiled entry")
        );
        Ok(())
    }

    #[test]
    fn hap_rejects_missing_or_invalid_native_cloud_library() -> Result<()> {
        let temp = test_temp()?;
        let root = temp.path();
        let metadata = json!({
            "bundleName": "fixture.app",
            "versionName": "test",
            "versionCode": 1
        });
        let generated = root.join("generated");
        fs::create_dir_all(&generated)?;
        let hap = root.join("missing-native.hap");

        for native in [None, Some(b"not an ELF library".as_slice())] {
            build_hap_fixture(&hap, &metadata, b"compiled", native, &[])?;
            let err = verify_hap(&hap, &metadata, &generated).unwrap_err();
            assert!(err.to_string().contains("native cloud library"), "{err}");
        }
        Ok(())
    }
}
