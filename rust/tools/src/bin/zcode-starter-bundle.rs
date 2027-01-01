//! Prepare or verify the packaged Mac gateway's private ZCode launcher.
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

const NAME: &str = "CMBZCodePipeStarter";
const IDENTIFIER: &str = "io.github.try2love.codexmobilebridge.zcode-pipe-starter";
const TEST_ID: &str = "io.github.try2love.codexmobilebridge.test";
const PRODUCT_ID: &str = "io.github.try2love.codexmobilebridge";
const HASH_KEY: &str = "CMBGatewayBrokerCDHashes";

trait Tools {
    fn check(&self, program: &str, args: &[String]) -> Result<()>;
    fn stdout(&self, program: &str, args: &[String]) -> Result<String>;
    fn stderr(&self, program: &str, args: &[String]) -> Result<String>;
}

struct SystemTools;

impl Tools for SystemTools {
    fn check(&self, program: &str, args: &[String]) -> Result<()> {
        let status = Command::new(program)
            .args(args)
            .status()
            .with_context(|| format!("cannot execute {program}"))?;
        ensure!(status.success(), "{program} failed: {status}");
        Ok(())
    }

    fn stdout(&self, program: &str, args: &[String]) -> Result<String> {
        let out = Command::new(program)
            .args(args)
            .output()
            .with_context(|| format!("cannot execute {program}"))?;
        ensure!(
            out.status.success(),
            "{program} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        Ok(String::from_utf8(out.stdout)?
            .trim_end_matches(['\r', '\n'])
            .to_owned())
    }

    fn stderr(&self, program: &str, args: &[String]) -> Result<String> {
        let out = Command::new(program)
            .args(args)
            .output()
            .with_context(|| format!("cannot execute {program}"))?;
        ensure!(
            out.status.success(),
            "{program} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        Ok(String::from_utf8(out.stderr)?
            .trim_end_matches(['\r', '\n'])
            .to_owned())
    }
}

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn helper_path(app: &Path) -> PathBuf {
    app.join("Contents/Helpers").join(format!("{NAME}.app"))
}

fn plist_extract(tools: &dyn Tools, file: &Path, key: &str, expect: &str) -> Result<String> {
    tools.stdout(
        "/usr/bin/plutil",
        &[
            "-extract".into(),
            key.into(),
            "raw".into(),
            "-expect".into(),
            expect.into(),
            "-o".into(),
            "-".into(),
            "--".into(),
            file.to_str().context("non-UTF-8 plist path")?.into(),
        ],
    )
}

fn render_starter_plist(hashes: &[String]) -> Result<String> {
    let mut xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>CFBundleExecutable</key>
	<string>{NAME}</string>
	<key>CFBundleIdentifier</key>
	<string>{IDENTIFIER}</string>
	<key>CFBundleName</key>
	<string>{NAME}</string>
	<key>CFBundlePackageType</key>
	<string>APPL</string>
	<key>CFBundleShortVersionString</key>
	<string>1.0</string>
	<key>CFBundleVersion</key>
	<string>1</string>
	<key>{HASH_KEY}</key>
	<array>
"#
    );
    for hex_hash in hashes {
        let bytes = hex::decode(hex_hash)?;
        ensure!(bytes.len() == 20, "Invalid CDHash length");
        xml.push_str("\t\t<data>");
        xml.push_str(&STANDARD.encode(bytes));
        xml.push_str("</data>\n");
    }
    xml.push_str("\t</array>\n\t<key>LSUIElement</key>\n\t<true/>\n</dict>\n</plist>\n");
    Ok(xml)
}

fn parse_cdhash(stderr: &str, arch: &str) -> Result<String> {
    for line in stderr.lines() {
        if let Some(hash) = line.strip_prefix("CDHash=") {
            ensure!(
                hash.len() == 40
                    && hash
                        .bytes()
                        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
                "Cannot identify the signed {arch} gateway"
            );
            return Ok(hash.to_owned());
        }
    }
    bail!("Cannot identify the signed {arch} gateway");
}

fn code_hashes(
    tools: &dyn Tools,
    binary: &Path,
    identifier: &str,
) -> Result<(Vec<String>, Vec<String>)> {
    let bin = binary.to_str().context("non-UTF-8 binary path")?;
    tools.check(
        "/usr/bin/codesign",
        &[
            "--verify".into(),
            "--strict".into(),
            format!("-R=identifier \"{identifier}\""),
            bin.into(),
        ],
    )?;
    let arch_line = tools.stdout("/usr/bin/lipo", &["-archs".into(), bin.into()])?;
    let arches: Vec<String> = arch_line.split_whitespace().map(str::to_owned).collect();
    ensure!(
        !arches.is_empty()
            && arches
                .iter()
                .all(|a| matches!(a.as_str(), "arm64" | "x86_64")),
        "Unexpected Mac gateway architecture"
    );
    let mut hashes = Vec::with_capacity(arches.len());
    for arch in &arches {
        let display = tools.stderr(
            "/usr/bin/codesign",
            &[
                "--display".into(),
                "--arch".into(),
                arch.clone(),
                "--verbose=4".into(),
                bin.into(),
            ],
        )?;
        hashes.push(parse_cdhash(&display, arch)?);
    }
    Ok((arches, hashes))
}

fn broker_hashes(tools: &dyn Tools, app: &Path) -> Result<(Vec<String>, Vec<String>)> {
    code_hashes(
        tools,
        &app.join("Contents/Resources/gateway/codex-mobile-gateway"),
        "codex-mobile-gateway",
    )
}

fn prepare(tools: &dyn Tools, root: &Path, app: &Path) -> Result<()> {
    let product = plist_extract(
        tools,
        &app.join("Contents/Info.plist"),
        "CFBundleIdentifier",
        "string",
    )?;
    ensure!(
        matches!(product.as_str(), TEST_ID | PRODUCT_ID),
        "Unexpected gateway application identifier"
    );
    let helper = helper_path(app);
    ensure!(
        !helper.try_exists()? && !helper.is_symlink(),
        "Build into a fresh gateway package"
    );
    let (arches, hashes) = broker_hashes(tools, app)?;
    let helpers_dir = helper.parent().context("missing Helpers directory")?;
    fs::create_dir_all(helpers_dir)?;
    let temp = tempfile::tempdir_in(helpers_dir)?;
    let staged = temp.path().join(helper.file_name().unwrap());
    let executable = staged.join("Contents/MacOS").join(NAME);
    fs::create_dir_all(executable.parent().unwrap())?;

    let source = root.join("bridge/platforms/macos/zcode-pipe-starter.m");
    let mut clang_args: Vec<String> = vec![
        "-fobjc-arc".into(),
        "-Wall".into(),
        "-Wextra".into(),
        "-Werror".into(),
        "-Os".into(),
    ];
    for arch in &arches {
        clang_args.push("-arch".into());
        clang_args.push(arch.clone());
    }
    clang_args.extend([
        "-framework".into(),
        "AppKit".into(),
        "-framework".into(),
        "Security".into(),
        source.to_str().context("non-UTF-8 starter source")?.into(),
        "-o".into(),
        executable
            .to_str()
            .context("non-UTF-8 starter target")?
            .into(),
    ]);
    tools.check("/usr/bin/clang", &clang_args)?;
    fs::write(
        staged.join("Contents/Info.plist"),
        render_starter_plist(&hashes)?,
    )?;
    fs::rename(staged, helper)?;
    Ok(())
}

fn verify(tools: &dyn Tools, app: &Path) -> Result<()> {
    let helper = helper_path(app);
    let (arches, hashes) = broker_hashes(tools, app)?;
    let info = helper.join("Contents/Info.plist");
    ensure!(
        plist_extract(tools, &info, "CFBundleIdentifier", "string")? == IDENTIFIER
            && plist_extract(tools, &info, "CFBundleExecutable", "string")? == NAME
            && plist_extract(tools, &info, "LSUIElement", "bool")? == "true"
            && plist_extract(tools, &info, HASH_KEY, "array")? == hashes.len().to_string(),
        "Mac launcher does not match the final signed gateway"
    );
    for (index, expected_hex) in hashes.iter().enumerate() {
        let raw_b64 = plist_extract(tools, &info, &format!("{HASH_KEY}.{index}"), "data")?;
        ensure!(
            hex::encode(STANDARD.decode(raw_b64.trim())?) == *expected_hex,
            "Mac launcher does not match the final signed gateway"
        );
    }
    let starter_exec = helper.join("Contents/MacOS").join(NAME);
    let mut lipo_args = vec![
        starter_exec
            .to_str()
            .context("non-UTF-8 starter binary")?
            .into(),
        "-verify_arch".into(),
    ];
    lipo_args.extend(arches);
    tools.check("/usr/bin/lipo", &lipo_args)?;
    tools.check(
        "/usr/bin/codesign",
        &[
            "--verify".into(),
            "--strict".into(),
            format!("-R=identifier \"{IDENTIFIER}\""),
            helper.to_str().context("non-UTF-8 helper path")?.into(),
        ],
    )
}

fn identity(tools: &dyn Tools, app: &Path) -> Result<Value> {
    verify(tools, app)?;
    let product = plist_extract(
        tools,
        &app.join("Contents/Info.plist"),
        "CFBundleIdentifier",
        "string",
    )?;
    ensure!(
        matches!(product.as_str(), PRODUCT_ID | TEST_ID),
        "Unexpected gateway application identifier"
    );
    let broker = app.join("Contents/Resources/gateway/codex-mobile-gateway");
    let starter = helper_path(app).join("Contents/MacOS").join(NAME);
    let (_, broker_cd) = code_hashes(tools, &broker, "codex-mobile-gateway")?;
    let (_, starter_cd) = code_hashes(tools, &starter, IDENTIFIER)?;
    let update: Value = serde_json::from_slice(&fs::read(
        app.join("Contents/Resources/update-version.json"),
    )?)?;
    let version = update["version"]
        .as_str()
        .filter(|s| !s.is_empty())
        .context("missing update-version.json version")?;
    Ok(json!({
        "schema": 1,
        "purpose": "cmb-zcode-local-components",
        "product": product,
        "version": version,
        "components": {
            "broker": {
                "sha256": hex::encode(Sha256::digest(fs::read(&broker)?)),
                "cdhashes": broker_cd,
            },
            "starter": {
                "sha256": hex::encode(Sha256::digest(fs::read(&starter)?)),
                "cdhashes": starter_cd,
            }
        }
    }))
}

fn main() -> Result<()> {
    let usage = "Usage: zcode-starter-bundle <prepare|verify|identity> <app>";
    let mut args = env::args().skip(1);
    let op = args.next().context(usage)?;
    if matches!(op.as_str(), "-h" | "--help") {
        println!("{usage}");
        return Ok(());
    }
    let app = PathBuf::from(args.next().context(usage)?);
    ensure!(
        args.next().is_none() && !app.as_os_str().is_empty(),
        "{usage}"
    );
    let tools = SystemTools;
    match op.as_str() {
        "prepare" => prepare(&tools, &repo_root(), &app),
        "verify" => verify(&tools, &app),
        "identity" => {
            println!("{}", serde_json::to_string(&identity(&tools, &app)?)?);
            Ok(())
        }
        _ => bail!("{usage}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    struct FakeMacTools {
        product: String,
        arches: Vec<String>,
        broker_cd: Vec<String>,
        starter_cd: Vec<String>,
        calls: RefCell<Vec<(String, Vec<String>)>>,
    }

    impl Tools for FakeMacTools {
        fn check(&self, program: &str, args: &[String]) -> Result<()> {
            self.calls
                .borrow_mut()
                .push((program.to_owned(), args.to_vec()));
            if program == "/usr/bin/clang" {
                let out = Path::new(&args[args.len() - 1]);
                fs::write(out, b"compiled-starter")?;
            }
            Ok(())
        }

        fn stdout(&self, program: &str, args: &[String]) -> Result<String> {
            if program == "/usr/bin/lipo" && args.first().map(String::as_str) == Some("-archs") {
                return Ok(self.arches.join(" "));
            }
            if program == "/usr/bin/plutil" {
                let key = &args[1];
                let file = Path::new(&args[args.len() - 1]);
                if file.ends_with("Contents/Info.plist") && !file.to_string_lossy().contains(NAME) {
                    return Ok(self.product.clone());
                }
                let xml = fs::read_to_string(file)?;
                return match key.as_str() {
                    "CFBundleIdentifier" => {
                        Ok(extract_xml_tag(&xml, "CFBundleIdentifier", "string")?)
                    }
                    "CFBundleExecutable" => {
                        Ok(extract_xml_tag(&xml, "CFBundleExecutable", "string")?)
                    }
                    "LSUIElement" => Ok(xml
                        .contains("<key>LSUIElement</key>\n\t<true/>")
                        .to_string()),
                    HASH_KEY => Ok(xml.matches("<data>").count().to_string()),
                    other if other.starts_with("CMBGatewayBrokerCDHashes.") => {
                        let idx: usize = other.rsplit_once('.').unwrap().1.parse()?;
                        xml.split("<data>")
                            .nth(idx + 1)
                            .and_then(|s| s.split("</data>").next())
                            .map(str::to_owned)
                            .context("missing data index")
                    }
                    _ => bail!("unexpected plist key {key}"),
                };
            }
            bail!("unexpected stdout command {program}")
        }

        fn stderr(&self, program: &str, args: &[String]) -> Result<String> {
            ensure!(program == "/usr/bin/codesign", "unexpected stderr command");
            let arch = &args[2];
            let target = &args[4];
            let pos = self
                .arches
                .iter()
                .position(|a| a == arch)
                .context("missing arch")?;
            let hash = if target.contains(NAME) {
                &self.starter_cd[pos]
            } else {
                &self.broker_cd[pos]
            };
            Ok(format!("Identifier=fixture\nCDHash={hash}\n"))
        }
    }

    fn extract_xml_tag(xml: &str, key: &str, tag: &str) -> Result<String> {
        let marker = format!("<key>{key}</key>");
        let after = xml.split(&marker).nth(1).context("missing key")?;
        let open = format!("<{tag}>");
        let close = format!("</{tag}>");
        Ok(after
            .split(&open)
            .nth(1)
            .and_then(|s| s.split(&close).next())
            .context("missing value")?
            .to_owned())
    }

    #[test]
    fn prepare_verify_identity_and_tamper_rejection() -> Result<()> {
        let root = repo_root();
        let tmp_base = root.join(".tmp");
        fs::create_dir_all(&tmp_base)?;
        let temp = tempfile::tempdir_in(&tmp_base)?;
        let app = temp.path().join("Codex Mobile Bridge.app");
        let broker = app.join("Contents/Resources/gateway/codex-mobile-gateway");
        fs::create_dir_all(broker.parent().unwrap())?;
        fs::write(&broker, b"signed-broker-bytes")?;
        fs::write(app.join("Contents/Info.plist"), "fixture")?;
        fs::write(
            app.join("Contents/Resources/update-version.json"),
            r#"{"version":"0.1.1"}"#,
        )?;

        let mut tools = FakeMacTools {
            product: PRODUCT_ID.into(),
            arches: vec!["arm64".into(), "x86_64".into()],
            broker_cd: vec!["a".repeat(40), "b".repeat(40)],
            starter_cd: vec!["c".repeat(40), "d".repeat(40)],
            calls: RefCell::new(Vec::new()),
        };

        prepare(&tools, &root, &app)?;
        assert!(prepare(&tools, &root, &app).is_err());
        verify(&tools, &app)?;
        let record = identity(&tools, &app)?;
        assert_eq!(record["product"], PRODUCT_ID);
        assert_eq!(record["version"], "0.1.1");
        assert_eq!(
            record["components"]["broker"]["cdhashes"],
            json!(["a".repeat(40), "b".repeat(40)])
        );
        assert_eq!(
            record["components"]["starter"]["cdhashes"],
            json!(["c".repeat(40), "d".repeat(40)])
        );

        tools.broker_cd[0] = "e".repeat(40);
        assert!(verify(&tools, &app).is_err());

        tools.product = "com.example.untrusted".into();
        let fresh = temp.path().join("Untrusted.app");
        fs::create_dir_all(fresh.join("Contents"))?;
        fs::write(fresh.join("Contents/Info.plist"), "fixture")?;
        assert!(prepare(&tools, &root, &fresh).is_err());
        Ok(())
    }
}
