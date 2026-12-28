//! Build an unsigned device IPA and a tracked-source Xcode ZIP; never installs SDKs.
#[allow(dead_code)]
#[path = "mobile_zip/mod.rs"]
mod mobile_zip;

use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

pub const SOURCE_PATHS: &[&str] = &[
    "mobile/ios",
    "mobile/shared/web",
    "mobile/shared/cloud",
    "native/bridge-vnt",
    "web",
    "Cargo.toml",
    "Cargo.lock",
    "rust/tools/Cargo.toml",
    "rust/tools/src/lib.rs",
    "rust/tools/src/browser_fixtures/mod.rs",
    "rust/tools/src/browser_fixtures/http_common.rs",
    "rust/tools/src/web_assets.rs",
    "rust/web-assets/renderers.rs",
    "rust/tools/src/bin/mobile_zip/mod.rs",
    "rust/tools/src/bin/build-offline-shell.rs",
    "rust/tools/src/bin/build_dependencies.rs",
    "rust/tools/src/bin/native_build_paths.rs",
    "rust/tools/src/bin/build-mobile-cloud-prototype.rs",
    "scripts/build-dependencies.json",
    "mobile/README.md",
    "mobile/NOTICE.md",
    "mobile/licenses",
    "LICENSE",
    "NOTICE",
    "README.md",
];

pub const REQUIRED_SOURCES: &[&str] = &[
    "rust/web-assets/renderers.rs",
    "mobile/ios/BridgePreview.xcodeproj/project.pbxproj",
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
    "mobile/ios/BridgePreview/Info.plist",
    "mobile/ios/BridgePreview/CloudAccount.swift",
    "mobile/shared/cloud/Cargo.toml",
    "mobile/shared/cloud/Cargo.lock",
    "mobile/shared/cloud/build.rs",
    "mobile/shared/cloud/LICENSE.upstream",
    "native/bridge-vnt/Cargo.toml",
    "native/bridge-vnt/Cargo.lock",
    "native/bridge-vnt/src/lib.rs",
    "native/bridge-vnt/vendor/vnt-core/Cargo.toml",
    "native/bridge-vnt/vendor/vnt-core/LICENSE",
    "native/bridge-vnt/upstream.json",
    "rust/tools/src/bin/build-mobile-cloud-prototype.rs",
    "rust/tools/src/bin/native_build_paths.rs",
    "mobile/shared/web/channel-link.js",
    "mobile/shared/web/mobile-ui.js",
    "mobile/shared/web/mobile-clipboard.js",
    "mobile/shared/web/mobile-system-bars.js",
    "mobile/shared/web/mobile-offline.js",
    "mobile/ios/BridgePreview/OfflineArchive.swift",
    "web/index.html",
    "web/assets.json",
    "rust/tools/src/bin/build-offline-shell.rs",
    "web/features/chat/offline-reader/offline-reader.js",
    "web/features/chat/offline-reader/hot-offline.js",
    "web/client-icons/codex.png",
    "web/client-icons/claude.png",
    "web/client-icons/deepseek.png",
    "web/client-icons/zcode.png",
    "mobile/README.md",
    "LICENSE",
    "NOTICE",
];

const APP_RESOURCES: &[&str] = &[
    "channel-link.js",
    "mobile-ui.js",
    "mobile-clipboard.js",
    "mobile-system-bars.js",
    "mobile-offline.js",
    "offline-shell/manifest.json",
    "offline-shell/index.html",
    "offline-shell/bootstrap.js",
    "offline-shell/app.js",
    "codex.png",
    "claude.png",
    "deepseek.png",
    "zcode.png",
    "LICENSE",
    "NOTICE",
    "LICENSE.upstream",
    "VNT-Apache-2.0.txt",
    "Mobile-NOTICE.md",
];

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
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
) -> Result<usize>
where
    F: FnOnce(&Path, &[&str]) -> Result<Vec<String>>,
    S: Fn(&Path) -> bool,
{
    let raw = list_files(root, SOURCE_PATHS)?;
    let mut unique: BTreeSet<String> = BTreeSet::new();
    for name in raw {
        if !name.is_empty() && !name.split('/').any(|part| part == "xcuserdata") {
            unique.insert(name);
        }
    }
    for &req in REQUIRED_SOURCES {
        ensure!(
            unique.contains(req),
            "The tracked iOS source archive is missing project resources: {req}"
        );
    }
    let root_canon = fs::canonicalize(root)?;
    let names: Vec<String> = unique.into_iter().collect();
    for name in &names {
        let file = root.join(name);
        let meta = fs::symlink_metadata(&file);
        let is_regular = meta.as_ref().is_ok_and(|m| m.is_file());
        if is_symlink_fn(&file)
            || meta.as_ref().is_ok_and(|m| m.file_type().is_symlink())
            || !is_regular
        {
            bail!("Source archive only accepts regular tracked project files: {name}");
        }
        let file_canon = fs::canonicalize(&file)?;
        ensure!(
            file_canon.starts_with(&root_canon),
            "Source archive only accepts regular tracked project files: {name}"
        );
    }
    mobile_zip::create_zip_from_root(root, &names, destination)?;
    mobile_zip::test_zip_integrity(destination).context("Invalid iOS source ZIP.")?;
    Ok(names.len())
}

pub fn source_archive(root: &Path, destination: &Path) -> Result<usize> {
    source_archive_with(root, destination, git_ls_files, |p| p.is_symlink())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PlistVal {
    Str(String),
    Bool(bool),
    Dict(BTreeMap<String, PlistVal>),
    Array(Vec<PlistVal>),
    Other,
}

impl PlistVal {
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::Str(s) => Some(s),
            _ => None,
        }
    }
    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(b) => Some(*b),
            _ => None,
        }
    }
    pub fn as_dict(&self) -> Option<&BTreeMap<String, PlistVal>> {
        match self {
            Self::Dict(d) => Some(d),
            _ => None,
        }
    }
    pub fn as_array(&self) -> Option<&[PlistVal]> {
        match self {
            Self::Array(a) => Some(a),
            _ => None,
        }
    }
}

fn xml_unescape(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

struct XmlCursor<'a> {
    src: &'a str,
    pos: usize,
}

impl<'a> XmlCursor<'a> {
    fn new(src: &'a str) -> Self {
        Self { src, pos: 0 }
    }

    fn skip_trivia(&mut self) -> Result<()> {
        loop {
            let rest = &self.src[self.pos..];
            let trimmed = rest.trim_start();
            self.pos += rest.len() - trimmed.len();
            let rest = &self.src[self.pos..];
            if rest.starts_with("<?") {
                let end = rest
                    .find("?>")
                    .context("unterminated XML processing instruction")?;
                self.pos += end + 2;
            } else if rest.starts_with("<!--") {
                let end = rest.find("-->").context("unterminated XML comment")?;
                self.pos += end + 3;
            } else if rest.starts_with("<!DOCTYPE") {
                let end = rest.find('>').context("unterminated XML DOCTYPE")?;
                self.pos += end + 1;
            } else {
                break;
            }
        }
        Ok(())
    }

    fn next_tag(&mut self) -> Result<Option<(String, bool, bool)>> {
        self.skip_trivia()?;
        if self.pos >= self.src.len() {
            return Ok(None);
        }
        let rest = &self.src[self.pos..];
        ensure!(rest.starts_with('<'), "expected XML tag in plist");
        let end = rest.find('>').context("unterminated XML tag in plist")?;
        let raw = rest[1..end].trim();
        self.pos += end + 1;
        let is_closing = raw.starts_with('/');
        let is_self_closing = !is_closing && raw.ends_with('/');
        let inner = raw.trim_start_matches('/').trim_end_matches('/').trim();
        let name = inner.split_whitespace().next().unwrap_or("").to_owned();
        Ok(Some((name, is_closing, is_self_closing)))
    }

    fn read_text_until_close(&mut self, tag: &str) -> Result<String> {
        let close = format!("</{tag}>");
        let rest = &self.src[self.pos..];
        let end = rest
            .find(&close)
            .with_context(|| format!("missing closing tag {close}"))?;
        let text = xml_unescape(&rest[..end]);
        self.pos += end + close.len();
        Ok(text)
    }

    fn parse_value(&mut self) -> Result<PlistVal> {
        let (tag, is_closing, self_closing) =
            self.next_tag()?.context("unexpected EOF in plist")?;
        ensure!(!is_closing, "unexpected closing tag </{tag}>");
        self.parse_value_for_tag(&tag, self_closing)
    }

    fn parse_value_for_tag(&mut self, tag: &str, self_closing: bool) -> Result<PlistVal> {
        match tag {
            "true" => {
                if !self_closing {
                    let _ = self.read_text_until_close("true")?;
                }
                Ok(PlistVal::Bool(true))
            }
            "false" => {
                if !self_closing {
                    let _ = self.read_text_until_close("false")?;
                }
                Ok(PlistVal::Bool(false))
            }
            "string" => {
                if self_closing {
                    Ok(PlistVal::Str(String::new()))
                } else {
                    Ok(PlistVal::Str(self.read_text_until_close("string")?))
                }
            }
            "dict" => {
                let mut map = BTreeMap::new();
                if self_closing {
                    return Ok(PlistVal::Dict(map));
                }
                loop {
                    let (next, closing, sc) =
                        self.next_tag()?.context("unterminated <dict> in plist")?;
                    if closing {
                        ensure!(next == "dict", "mismatched closing tag </{next}> in <dict>");
                        break;
                    }
                    ensure!(next == "key", "expected <key> in <dict>, found <{next}>");
                    let key = if sc {
                        String::new()
                    } else {
                        self.read_text_until_close("key")?
                    };
                    let val = self.parse_value()?;
                    map.insert(key, val);
                }
                Ok(PlistVal::Dict(map))
            }
            "array" => {
                let mut items = Vec::new();
                if self_closing {
                    return Ok(PlistVal::Array(items));
                }
                loop {
                    let (next, closing, sc) =
                        self.next_tag()?.context("unterminated <array> in plist")?;
                    if closing {
                        ensure!(
                            next == "array",
                            "mismatched closing tag </{next}> in <array>"
                        );
                        break;
                    }
                    items.push(self.parse_value_for_tag(&next, sc)?);
                }
                Ok(PlistVal::Array(items))
            }
            other => {
                if !self_closing {
                    let _ = self.read_text_until_close(other)?;
                }
                Ok(PlistVal::Other)
            }
        }
    }
}

pub fn load_plist_dict(path: &Path) -> Result<BTreeMap<String, PlistVal>> {
    let raw = fs::read(path).with_context(|| format!("missing plist {}", path.display()))?;
    let xml_bytes = if raw.starts_with(b"bplist00") {
        ensure!(
            cfg!(target_os = "macos"),
            "binary plist conversion requires macOS plutil: {}",
            path.display()
        );
        let out = Command::new("plutil")
            .args(["-convert", "xml1", "-o", "-"])
            .arg(path)
            .output()
            .context("failed to run plutil")?;
        ensure!(
            out.status.success(),
            "plutil failed on {}: {}",
            path.display(),
            String::from_utf8_lossy(&out.stderr).trim()
        );
        out.stdout
    } else {
        raw
    };
    let text = String::from_utf8(xml_bytes).context("plist XML is not valid UTF-8")?;
    let mut cursor = XmlCursor::new(&text);
    let (root_tag, closing, self_closing) = cursor.next_tag()?.context("empty plist document")?;
    ensure!(
        root_tag == "plist" && !closing && !self_closing,
        "expected <plist> root element"
    );
    let val = cursor.parse_value()?;
    match val {
        PlistVal::Dict(d) => Ok(d),
        _ => bail!("expected root <dict> in plist {}", path.display()),
    }
}

pub fn verify_app_with<F>(app: &Path, version: &str, build: &str, mut check_arch: F) -> Result<()>
where
    F: FnMut(&Path) -> Result<()>,
{
    let short_version = version.split_once('-').map_or(version, |(head, _)| head);
    let targets = [
        (app.to_owned(), "io.github.try2love.codexbridge.preview"),
        (
            app.join("PlugIns/BridgeActivity.appex"),
            "io.github.try2love.codexbridge.preview.activity",
        ),
        (
            app.join("PlugIns/BridgeNotifications.appex"),
            "io.github.try2love.codexbridge.preview.notifications",
        ),
    ];
    for (bundle, identifier) in &targets {
        let info = load_plist_dict(&bundle.join("Info.plist"))?;
        let bundle_id = info.get("CFBundleIdentifier").and_then(PlistVal::as_str);
        let bundle_short = info
            .get("CFBundleShortVersionString")
            .and_then(PlistVal::as_str);
        let bundle_ver = info.get("CFBundleVersion").and_then(PlistVal::as_str);
        if bundle_id != Some(*identifier)
            || bundle_short != Some(short_version)
            || bundle_ver != Some(build)
        {
            bail!("iOS bundle identity/version mismatch: {}", bundle.display());
        }
        let exec_name = info
            .get("CFBundleExecutable")
            .and_then(PlistVal::as_str)
            .context("missing CFBundleExecutable")?;
        let executable = bundle.join(exec_name);
        if !executable.is_file() || fs::metadata(&executable)?.len() == 0 {
            bail!("Missing iOS executable: {}", executable.display());
        }
        if bundle.join("embedded.mobileprovision").exists()
            || bundle.join("_CodeSignature").exists()
        {
            bail!("Expected an unsigned iOS bundle: {}", bundle.display());
        }
        check_arch(&executable)?;
    }

    for name in APP_RESOURCES {
        if !app.join(name).is_file() {
            bail!("Missing iOS resource: {name}");
        }
    }
    let app_info = load_plist_dict(&app.join("Info.plist"))?;
    if app_info
        .get("BridgeReleaseVersion")
        .and_then(PlistVal::as_str)
        != Some(version)
    {
        bail!("iOS update channel version does not match the release.");
    }
    Ok(())
}

pub fn verify_app(app: &Path, version: &str, build: &str) -> Result<()> {
    verify_app_with(app, version, build, |executable| {
        let status = Command::new("xcrun")
            .arg("lipo")
            .arg(executable)
            .args(["-verify_arch", "arm64"])
            .status()
            .context("failed to run xcrun lipo")?;
        ensure!(
            status.success(),
            "xcrun lipo -verify_arch arm64 failed for {}",
            executable.display()
        );
        Ok(())
    })
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        let from = entry.path();
        let to = dst.join(entry.file_name());
        if ty.is_dir() {
            copy_dir_recursive(&from, &to)?;
        } else {
            fs::copy(&from, &to)?;
        }
    }
    Ok(())
}

struct Options {
    source_only: bool,
    output_dir: PathBuf,
}

impl Options {
    fn parse(root: &Path, mut args: impl Iterator<Item = String>) -> Result<Option<Self>> {
        let usage = "Usage: build-mobile-ios [--source-only] [--output-dir PATH]";
        let mut source_only = false;
        let mut output_dir = root.join("dist/mobile-preview");
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "-h" | "--help" => {
                    println!("{usage}");
                    return Ok(None);
                }
                "--source-only" => source_only = true,
                "--output-dir" => {
                    let v = args.next().context("missing --output-dir value")?;
                    ensure!(!v.is_empty(), "{usage}");
                    output_dir = PathBuf::from(v);
                }
                other if other.starts_with("--output-dir=") => {
                    let v = &other["--output-dir=".len()..];
                    ensure!(!v.is_empty(), "{usage}");
                    output_dir = PathBuf::from(v);
                }
                _ => bail!("{usage}"),
            }
        }
        Ok(Some(Self {
            source_only,
            output_dir,
        }))
    }
}

fn main() -> Result<()> {
    let root = repo_root();
    let Some(options) = Options::parse(&root, env::args().skip(1))? else {
        return Ok(());
    };
    let output = std::path::absolute(&options.output_dir)?;
    fs::create_dir_all(&output)?;

    let pkg: Value = serde_json::from_slice(&fs::read(root.join("package.json"))?)?;
    let version = pkg["version"]
        .as_str()
        .context("missing version in package.json")?;
    let metadata = load_plist_dict(&root.join("mobile/ios/BridgePreview/Info.plist"))?;
    let release_ver = metadata
        .get("BridgeReleaseVersion")
        .and_then(PlistVal::as_str);
    ensure!(
        release_ver == Some(version),
        "iOS metadata must match package.json before building."
    );
    let build_number = metadata
        .get("CFBundleVersion")
        .and_then(PlistVal::as_str)
        .context("missing CFBundleVersion in Info.plist")?;

    let prefix = format!("Codex-Mobile-Bridge-{version}-iOS");
    if !options.source_only {
        ensure!(
            cfg!(target_os = "macos"),
            "The unsigned IPA requires macOS and Xcode with the iOS platform installed."
        );
        let work_root = env::var_os("BRIDGE_MOBILE_TEST_WORK")
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| root.join(".tmp"));
        fs::create_dir_all(&work_root)?;
        let temp = tempfile::Builder::new()
            .prefix("ios-release-")
            .tempdir_in(&work_root)?;
        let work = temp.path();

        let status = Command::new("xcodebuild")
            .current_dir(&root)
            .arg("-project")
            .arg(root.join("mobile/ios/BridgePreview.xcodeproj"))
            .args([
                "-target",
                "BridgePreview",
                "-configuration",
                "Release",
                "-sdk",
                "iphoneos",
            ])
            .arg(format!("SYMROOT={}", work.join("products").display()))
            .arg(format!("OBJROOT={}", work.join("intermediates").display()))
            .arg(format!(
                "CLANG_MODULE_CACHE_PATH={}",
                work.join("module-cache").display()
            ))
            .args(["CODE_SIGNING_ALLOWED=NO", "build"])
            .status()
            .context("failed to run xcodebuild")?;
        ensure!(status.success(), "xcodebuild failed with {status}");

        let app = work.join("products/Release-iphoneos/BridgePreview.app");
        verify_app(&app, version, build_number)?;
        let payload = work.join("Payload");
        fs::create_dir_all(&payload)?;
        copy_dir_recursive(&app, &payload.join("BridgePreview.app"))?;

        let ipa = output.join(format!("{prefix}-unsigned.ipa"));
        let ditto = Command::new("ditto")
            .args(["-c", "-k", "--norsrc", "--keepParent"])
            .arg(&payload)
            .arg(&ipa)
            .status()
            .context("failed to run ditto")?;
        ensure!(ditto.success(), "ditto failed with {ditto}");

        mobile_zip::test_zip_integrity(&ipa).context("Invalid unsigned IPA.")?;
        let members = mobile_zip::list_zip_members(&ipa)?;
        ensure!(
            members
                .iter()
                .any(|m| m == "Payload/BridgePreview.app/Info.plist"),
            "Invalid unsigned IPA."
        );
        let ipa_sha = hex::encode(Sha256::digest(fs::read(&ipa)?));
        println!("{}", ipa.display());
        println!("SHA-256 {ipa_sha}");
    }

    let archive = output.join(format!("{prefix}-source.zip"));
    let count = source_archive(&root, &archive)?;
    let zip_sha = hex::encode(Sha256::digest(fs::read(&archive)?));
    println!("{}", archive.display());
    println!("Tracked source files: {count}");
    println!("SHA-256 {zip_sha}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    fn test_temp() -> Result<tempfile::TempDir> {
        let root = repo_root();
        let temporary_root = env::var_os("BRIDGE_MOBILE_TEST_WORK")
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| root.join(".tmp"));
        fs::create_dir_all(&temporary_root)?;
        Ok(tempfile::Builder::new()
            .prefix("ios-source-test-")
            .tempdir_in(temporary_root)?)
    }

    fn seed_required_sources(dir: &Path) -> Result<Vec<String>> {
        for &name in REQUIRED_SOURCES {
            let file = dir.join(name);
            if let Some(parent) = file.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::write(&file, "tracked fixture")?;
        }
        Ok(REQUIRED_SOURCES.iter().map(|s| (*s).to_owned()).collect())
    }

    fn write_info_plist(
        path: &Path,
        identifier: &str,
        short_version: &str,
        build: &str,
        executable: &str,
        release_version: &str,
    ) -> Result<()> {
        let xml = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleIdentifier</key>
    <string>{identifier}</string>
    <key>CFBundleShortVersionString</key>
    <string>{short_version}</string>
    <key>CFBundleVersion</key>
    <string>{build}</string>
    <key>CFBundleExecutable</key>
    <string>{executable}</string>
    <key>BridgeReleaseVersion</key>
    <string>{release_version}</string>
</dict>
</plist>
"#
        );
        fs::write(path, xml)?;
        Ok(())
    }

    #[test]
    fn app_declares_single_window_scene_lifecycle() -> Result<()> {
        let root = repo_root();
        let info = load_plist_dict(&root.join("mobile/ios/BridgePreview/Info.plist"))?;
        let manifest = info
            .get("UIApplicationSceneManifest")
            .and_then(PlistVal::as_dict)
            .context("missing UIApplicationSceneManifest")?;
        assert_eq!(
            manifest
                .get("UIApplicationSupportsMultipleScenes")
                .and_then(PlistVal::as_bool),
            Some(false)
        );
        let configurations = manifest
            .get("UISceneConfigurations")
            .and_then(PlistVal::as_dict)
            .and_then(|d| d.get("UIWindowSceneSessionRoleApplication"))
            .and_then(PlistVal::as_array)
            .context("missing UIWindowSceneSessionRoleApplication")?;
        assert_eq!(configurations.len(), 1);
        let delegate = configurations[0]
            .as_dict()
            .and_then(|d| d.get("UISceneDelegateClassName"))
            .and_then(PlistVal::as_str);
        assert_eq!(delegate, Some("$(PRODUCT_MODULE_NAME).SceneDelegate"));
        Ok(())
    }

    #[test]
    fn cold_launch_notification_is_retried_when_scene_becomes_active() -> Result<()> {
        let root = repo_root();
        let source = fs::read_to_string(root.join("mobile/ios/BridgePreview/App.swift"))?
            .replace("\r\n", "\n");
        let scene_start = source
            .find("final class SceneDelegate")
            .context("missing SceneDelegate")?;
        let scene_end = source
            .find("final class NoRedirect")
            .context("missing NoRedirect")?;
        let scene = &source[scene_start..scene_end];

        let will_connect_start = scene
            .find("func scene(_ scene: UIScene, willConnectTo")
            .context("missing willConnectTo")?;
        let will_connect = &scene[will_connect_start..];
        let will_connect_end = will_connect
            .find("\n    }")
            .context("missing willConnectTo end")?;
        assert!(
            will_connect[..will_connect_end].contains("connectionOptions.notificationResponse")
        );

        let active_start = scene
            .find("func sceneDidBecomeActive")
            .context("missing sceneDidBecomeActive")?;
        let active = &scene[active_start..];
        let active_end = active
            .find("\n    }")
            .context("missing sceneDidBecomeActive end")?;
        assert!(active[..active_end].contains("openPendingNotification()"));
        Ok(())
    }

    #[test]
    fn source_zip_uses_tracked_inputs_and_preserves_project_relative_resources() -> Result<()> {
        let temp = test_temp()?;
        let root = temp.path();
        let mut names = seed_required_sources(root)?;
        fs::write(root.join("mobile/ios/secret.p12"), "untracked secret")?;
        names.push("mobile/ios/BridgePreview.xcodeproj/xcuserdata/local.xcuserstate".into());

        let captured_paths: RefCell<Vec<String>> = RefCell::new(Vec::new());
        let archive = root.join("source.zip");
        let count = source_archive_with(
            root,
            &archive,
            |_, paths| {
                *captured_paths.borrow_mut() = paths.iter().map(|p| (*p).to_owned()).collect();
                Ok(names)
            },
            |_| false,
        )?;
        assert_eq!(count, REQUIRED_SOURCES.len());
        assert!(
            captured_paths
                .borrow()
                .iter()
                .any(|p| p == "native/bridge-vnt")
        );

        let members: BTreeSet<String> = mobile_zip::list_zip_members(&archive)?
            .into_iter()
            .filter(|m| !m.ends_with('/'))
            .collect();
        let expected: BTreeSet<String> = REQUIRED_SOURCES.iter().map(|s| (*s).to_owned()).collect();
        assert_eq!(members, expected);
        assert!(!members.contains("mobile/ios/secret.p12"));
        assert!(members.contains("native/bridge-vnt/Cargo.toml"));
        assert!(members.contains("native/bridge-vnt/vendor/vnt-core/LICENSE"));
        Ok(())
    }

    #[test]
    fn source_zip_requires_all_project_resources() -> Result<()> {
        let temp = test_temp()?;
        let root = temp.path();
        let names = seed_required_sources(root)?;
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
    fn source_zip_rejects_links() -> Result<()> {
        let temp = test_temp()?;
        let root = temp.path();
        let names = seed_required_sources(root)?;
        let err = source_archive_with(root, &root.join("source.zip"), |_, _| Ok(names), |_| true)
            .unwrap_err();
        assert!(
            err.to_string().contains("regular tracked project files"),
            "{err}"
        );
        Ok(())
    }

    #[test]
    fn unsigned_app_requires_matching_extensions_resources_and_device_architecture() -> Result<()> {
        let temp = test_temp()?;
        let root = temp.path();
        let app = root.join("BridgePreview.app");
        let bundles = [
            (
                app.clone(),
                "BridgePreview",
                "io.github.try2love.codexbridge.preview",
            ),
            (
                app.join("PlugIns/BridgeActivity.appex"),
                "BridgeActivity",
                "io.github.try2love.codexbridge.preview.activity",
            ),
            (
                app.join("PlugIns/BridgeNotifications.appex"),
                "BridgeNotifications",
                "io.github.try2love.codexbridge.preview.notifications",
            ),
        ];
        for (bundle, stem, identifier) in &bundles {
            fs::create_dir_all(bundle)?;
            write_info_plist(
                &bundle.join("Info.plist"),
                identifier,
                "2.0.0",
                "27",
                stem,
                "2.0.0",
            )?;
            fs::write(bundle.join(stem), b"fixture executable")?;
        }
        for name in APP_RESOURCES {
            let p = app.join(name);
            if let Some(parent) = p.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::write(p, b"fixture resource")?;
        }

        let mut verified_executables = Vec::new();
        verify_app_with(&app, "2.0.0", "27", |exe| {
            verified_executables.push(exe.to_owned());
            Ok(())
        })?;
        assert_eq!(verified_executables.len(), 3);

        fs::remove_file(app.join("LICENSE.upstream"))?;
        let err = verify_app_with(&app, "2.0.0", "27", |_| Ok(())).unwrap_err();
        assert!(
            err.to_string()
                .contains("Missing iOS resource: LICENSE.upstream"),
            "{err}"
        );

        fs::write(app.join("LICENSE.upstream"), b"fixture upstream license")?;
        let err = verify_app_with(&app, "2.0.0", "28", |_| Ok(())).unwrap_err();
        assert!(
            err.to_string().contains("identity/version mismatch"),
            "{err}"
        );

        fs::write(
            app.join("embedded.mobileprovision"),
            b"private signing profile",
        )?;
        let err = verify_app_with(&app, "2.0.0", "27", |_| Ok(())).unwrap_err();
        assert!(err.to_string().contains("unsigned iOS bundle"), "{err}");
        fs::remove_file(app.join("embedded.mobileprovision"))?;

        for (bundle, stem, identifier) in &bundles {
            write_info_plist(
                &bundle.join("Info.plist"),
                identifier,
                "2.1.0",
                "31",
                stem,
                "2.1.0-preview.1",
            )?;
        }
        verify_app_with(&app, "2.1.0-preview.1", "31", |_| Ok(()))?;

        write_info_plist(
            &bundles[1].0.join("Info.plist"),
            bundles[1].2,
            "2.1.0-preview.1",
            "31",
            bundles[1].1,
            "2.1.0-preview.1",
        )?;
        let err = verify_app_with(&app, "2.1.0-preview.1", "31", |_| Ok(())).unwrap_err();
        assert!(
            err.to_string().contains("identity/version mismatch"),
            "{err}"
        );
        Ok(())
    }
}
