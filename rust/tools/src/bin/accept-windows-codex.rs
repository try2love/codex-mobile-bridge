//! Real official Codex lifecycle acceptance on a disposable hosted Windows runner.
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};
use uuid::Uuid;

mod windows_codex;

const BASELINE: &str = "2.2.3-preview.3";
const OFFICIAL_URL: &str = "https://persistent.oaistatic.com/codex-app-prod/ChatGPT-x64.msix";

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .unwrap()
        .to_owned()
}

fn require_hosted_windows_with(
    os: &str,
    actions: Option<&str>,
    runner: Option<&str>,
) -> Result<()> {
    ensure!(
        os == "windows" && actions == Some("true") && runner == Some("github-hosted"),
        "Only a disposable GitHub-hosted Windows runner is allowed"
    );
    Ok(())
}

fn require_hosted_windows() -> Result<()> {
    require_hosted_windows_with(
        env::consts::OS,
        env::var("GITHUB_ACTIONS").ok().as_deref(),
        env::var("RUNNER_ENVIRONMENT").ok().as_deref(),
    )
}

trait Runner {
    fn check_output(&self, program: &str, args: &[String], cwd: Option<&Path>) -> Result<String>;
    fn run_status(&self, program: &str, args: &[String], cwd: Option<&Path>) -> Result<()>;
    fn run_installer(&self, package: &Path, destination: &Path) -> Result<()>;
}

struct SystemRunner;

impl Runner for SystemRunner {
    fn check_output(&self, program: &str, args: &[String], cwd: Option<&Path>) -> Result<String> {
        let mut cmd = Command::new(program);
        cmd.args(args);
        if let Some(dir) = cwd {
            cmd.current_dir(dir);
        }
        let out = cmd.output()?;
        ensure!(
            out.status.success(),
            "{program} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        Ok(String::from_utf8(out.stdout)?)
    }

    fn run_status(&self, program: &str, args: &[String], cwd: Option<&Path>) -> Result<()> {
        let mut cmd = Command::new(program);
        cmd.args(args);
        if let Some(dir) = cwd {
            cmd.current_dir(dir);
        }
        ensure!(cmd.status()?.success(), "{program} failed");
        Ok(())
    }

    fn run_installer(&self, package: &Path, destination: &Path) -> Result<()> {
        let mut cmd = Command::new(package);
        cmd.arg("/S").env_remove("GH_TOKEN");
        // NSIS consumes the unquoted remainder of the command line after /D=.
        #[cfg(windows)]
        std::os::windows::process::CommandExt::raw_arg(
            &mut cmd,
            format!("/D={}", destination.display()),
        );
        #[cfg(not(windows))]
        cmd.arg(format!("/D={}", destination.display()));
        let mut child = cmd.spawn()?;
        windows_codex::wait_child(&mut child, 180)?;
        Ok(())
    }
}

fn valid_sha256_digest(digest: &str) -> bool {
    let Some(hex_part) = digest.strip_prefix("sha256:") else {
        return false;
    };
    hex_part.len() == 64
        && hex_part
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn previous_gateway_with(
    work: &Path,
    root: &Path,
    runner: &dyn Runner,
    guard: impl FnOnce() -> Result<()>,
) -> Result<PathBuf> {
    guard()?;
    let repo = "try2love/codex-mobile-bridge";
    let tag = format!("v{BASELINE}");
    let release_json = runner.check_output(
        "gh",
        &["api".into(), format!("repos/{repo}/releases/tags/{tag}")],
        None,
    )?;
    let release: Value = serde_json::from_str(&release_json)?;
    ensure!(
        release.get("draft") != Some(&Value::Bool(true))
            && release.get("prerelease") == Some(&Value::Bool(true))
            && release.get("tag_name").and_then(Value::as_str) == Some(tag.as_str()),
        "Expected the published Preview 3 baseline"
    );

    let destination = work.join("previous-preview");
    fs::create_dir(&destination)?;
    let name = format!("Codex-Mobile-Bridge-{BASELINE}-Windows-x64-Setup.exe");
    let assets: Vec<&Value> = release
        .get("assets")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter(|a| a.get("name").and_then(Value::as_str) == Some(name.as_str()))
                .collect()
        })
        .unwrap_or_default();
    ensure!(
        assets.len() == 1,
        "Expected exactly one official baseline installer"
    );
    let installer = assets[0];
    let size = installer.get("size").and_then(Value::as_u64).unwrap_or(0);
    let digest = installer
        .get("digest")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let expected_url = format!("https://github.com/{repo}/releases/download/{tag}/{name}");
    ensure!(
        installer.get("state").and_then(Value::as_str) == Some("uploaded")
            && size > 0
            && valid_sha256_digest(digest)
            && installer
                .get("browser_download_url")
                .and_then(Value::as_str)
                == Some(expected_url.as_str()),
        "Official baseline installer identity is incomplete"
    );

    runner.run_status(
        "gh",
        &[
            "release".into(),
            "download".into(),
            tag,
            "--repo".into(),
            repo.into(),
            "--dir".into(),
            destination.to_string_lossy().into_owned(),
            "--pattern".into(),
            name.clone(),
            "--pattern".into(),
            "bridge-update.json".into(),
        ],
        None,
    )?;

    let verify_script = r#"const fs=require('node:fs'),path=require('node:path');
const {manifest}=require('./desktop/features/updates/updater.cjs');
const info=manifest(fs.readFileSync(path.join(process.argv[1],'bridge-update.json')),
fs.readFileSync('desktop/features/updates/update-public-key.pem'),
{current:process.argv[2],expected:process.argv[2],platform:'win32',arch:'x64',format:'zip',intent:'switch-version'});
if(!info.asset)throw Error('Signed baseline update archive is missing');
console.log(JSON.stringify(info.asset));"#;
    runner.check_output(
        "node",
        &[
            "-e".into(),
            verify_script.into(),
            destination.to_string_lossy().into_owned(),
            BASELINE.into(),
        ],
        Some(root),
    )?;

    let package = destination.join(&name);
    let bytes = fs::read(&package)?;
    ensure!(
        bytes.len() as u64 == size
            && format!("sha256:{}", hex::encode(Sha256::digest(&bytes))) == digest,
        "Published baseline installer differs from its authenticated release digest"
    );
    Ok(package)
}

fn validate_safe_installer_paths(package: &Path, destination: &Path) -> Result<()> {
    let combined = format!(
        "{}{}",
        package.to_string_lossy(),
        destination.to_string_lossy()
    );
    ensure!(
        !combined
            .chars()
            .any(|c| matches!(c, '"' | '\r' | '\n' | '&' | '|' | '<' | '>' | '^' | '%')),
        "Unsafe isolated installer path"
    );
    Ok(())
}

fn install_gateway_with(
    package: &Path,
    destination: &Path,
    runner: &dyn Runner,
    guard: impl FnOnce() -> Result<()>,
) -> Result<PathBuf> {
    guard()?;
    validate_safe_installer_paths(package, destination)?;
    runner.run_installer(package, destination)?;
    let runtime = destination.join("resources/gateway/codex-mobile-gateway.exe");
    ensure!(runtime.is_file(), "Installed gateway runtime is missing");
    Ok(runtime)
}

fn powershell(command: &str, params: &Value) -> Result<Value> {
    require_hosted_windows()?;
    let full = format!(
        "$ErrorActionPreference='Stop'; $ProgressPreference='SilentlyContinue'; [Console]::OutputEncoding=[Text.UTF8Encoding]::new(); $params=ConvertFrom-Json $env:CMB_ACCEPTANCE_INPUT; {command}"
    );
    let utf16: Vec<u8> = full.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let encoded = STANDARD.encode(utf16);
    let out = Command::new("powershell")
        .env_remove("PSModulePath")
        .env_remove("GH_TOKEN")
        .env("CMB_ACCEPTANCE_INPUT", serde_json::to_string(params)?)
        .args(["-NoProfile", "-NonInteractive", "-EncodedCommand", &encoded])
        .output()?;
    ensure!(
        out.status.success(),
        "PowerShell command failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    Ok(serde_json::from_str(
        std::str::from_utf8(&out.stdout)?.trim_start_matches('\u{feff}'),
    )?)
}

fn config_leaves(value: &Value, prefix: &str, out: &mut BTreeMap<String, Value>) {
    if let Some(obj) = value.as_object() {
        for (k, item) in obj {
            let path = if prefix.is_empty() {
                k.clone()
            } else {
                format!("{prefix}.{k}")
            };
            if item.is_object() {
                config_leaves(item, &path, out);
            } else {
                out.insert(path, item.clone());
            }
        }
    }
}

fn flatten_config(value: &Value) -> BTreeMap<String, Value> {
    let mut out = BTreeMap::new();
    config_leaves(value, "", &mut out);
    out
}

fn native_bootstrap_additions(before: &Value, after: &Value) -> Result<Vec<String>> {
    let old = flatten_config(before);
    let new = flatten_config(after);
    for (k, v) in &old {
        ensure!(
            new.get(k) == Some(v),
            "Native first-run bootstrap overwrote existing configuration"
        );
    }
    let added: BTreeSet<String> = new
        .keys()
        .filter(|k| !old.contains_key(*k))
        .cloned()
        .collect();
    let plugins: BTreeSet<String> = [
        "documents",
        "pdf",
        "presentations",
        "spreadsheets",
        "template-creator",
    ]
    .into_iter()
    .map(|name| format!("plugins.{name}@openai-primary-runtime.enabled"))
    .collect();
    let mut allowed = plugins.clone();
    allowed.insert("marketplaces.openai-primary-runtime.source".into());
    allowed.insert("marketplaces.openai-primary-runtime.source_type".into());

    ensure!(
        added.is_subset(&allowed)
            && added
                .intersection(&plugins)
                .all(|k| new.get(k) == Some(&Value::Bool(true))),
        "Native first-run bootstrap added unexpected configuration fields"
    );
    Ok(added.into_iter().collect())
}

fn normalize_path_case(path: &Path) -> Result<String> {
    let resolved = if path.try_exists()? {
        fs::canonicalize(path)?
    } else {
        std::path::absolute(path)?
    };
    let s = resolved.to_string_lossy();
    Ok(if cfg!(windows) {
        s.to_ascii_lowercase()
    } else {
        s.into_owned()
    })
}

fn preserved_user_configuration(
    before: &Value,
    after: &Value,
    launcher: &Path,
) -> Result<Vec<String>> {
    let old = flatten_config(before);
    let new = flatten_config(after);
    let cli = "mcp_servers.node_repl.env.CODEX_CLI_PATH";
    let pipe = "mcp_servers.node_repl.env.SKY_CUA_NATIVE_PIPE_DIRECTORY";
    let runtime_keys = [cli, pipe];

    let stable_old: BTreeMap<&str, &Value> = old
        .iter()
        .filter(|(k, _)| !runtime_keys.contains(&k.as_str()))
        .map(|(k, v)| (k.as_str(), v))
        .collect();
    let stable_new: BTreeMap<&str, &Value> = new
        .iter()
        .filter(|(k, _)| !runtime_keys.contains(&k.as_str()))
        .map(|(k, v)| (k.as_str(), v))
        .collect();
    ensure!(
        stable_old == stable_new,
        "Native restart changed user configuration outside generated runtime references"
    );

    let cli_val = new
        .get(cli)
        .and_then(Value::as_str)
        .context("Native tool configuration does not use the verified packaged launcher")?;
    ensure!(
        normalize_path_case(Path::new(cli_val))? == normalize_path_case(launcher)?,
        "Native tool configuration does not use the verified packaged launcher"
    );

    let prefix = r"\\.\pipe\codex-computer-use-";
    let pipe_val = new
        .get(pipe)
        .and_then(Value::as_str)
        .filter(|s| s.starts_with(prefix))
        .context("Native computer-use pipe is not an official generated endpoint")?;
    let suffix = &pipe_val[prefix.len()..];
    let parsed =
        Uuid::parse_str(suffix).context("Native computer-use pipe generation is invalid")?;
    ensure!(
        parsed.to_string() == suffix,
        "Native computer-use pipe generation is invalid"
    );

    let mut changed: Vec<String> = runtime_keys
        .into_iter()
        .filter(|k| old.get(*k) != new.get(*k))
        .map(str::to_owned)
        .collect();
    changed.sort();
    Ok(changed)
}

fn quit_menu_ready(windows: &[Value]) -> bool {
    let main: Vec<&Map<String, Value>> = windows
        .iter()
        .filter_map(Value::as_object)
        .filter(|w| {
            w.get("selected") == Some(&Value::Bool(true))
                && w.get("visible") == Some(&Value::Bool(true))
        })
        .collect();
    if main.len() != 1 {
        return false;
    }
    let menus: Vec<&Map<String, Value>> = main[0]
        .get("menus")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_object)
                .filter(|item| {
                    item.get("id").and_then(Value::as_str)
                        == Some("application-menu-trigger-file-menu")
                        && item.get("pidMatches") == Some(&Value::Bool(true))
                        && item.get("type").and_then(Value::as_str) == Some("ControlType.MenuItem")
                        && item.get("enabled") == Some(&Value::Bool(true))
                        && item.get("offscreen") == Some(&Value::Bool(false))
                })
                .collect()
        })
        .unwrap_or_default();
    if menus.len() != 1 {
        return false;
    }
    let item = menus[0];
    let patterns: Vec<&str> = item
        .get("patterns")
        .and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    if patterns.contains(&"InvokePatternIdentifiers.Pattern") {
        return true;
    }
    patterns.contains(&"ExpandCollapsePatternIdentifiers.Pattern")
        && matches!(
            item.get("expandState").and_then(Value::as_str),
            Some("Collapsed" | "Expanded" | "PartiallyExpanded")
        )
}

fn main() -> Result<()> {
    let mut args = env::args().skip(1);
    if let Some(first) = args.next() {
        match first.as_str() {
            "-h" | "--help" => {
                println!(
                    "Usage: accept-windows-codex [--verify-menu JSON | --verify-bootstrap BEFORE AFTER | --verify-preserved BEFORE AFTER LAUNCHER]"
                );
                return Ok(());
            }
            "--verify-menu" => {
                let raw = args.next().context("missing --verify-menu JSON")?;
                ensure!(args.next().is_none(), "unexpected extra argument");
                let windows: Vec<Value> = serde_json::from_str(&raw)?;
                ensure!(quit_menu_ready(&windows), "quit menu is not ready");
                return Ok(());
            }
            "--verify-bootstrap" => {
                let before: Value = serde_json::from_str(&args.next().context("missing BEFORE")?)?;
                let after: Value = serde_json::from_str(&args.next().context("missing AFTER")?)?;
                ensure!(args.next().is_none(), "unexpected extra argument");
                println!(
                    "{}",
                    serde_json::to_string(&native_bootstrap_additions(&before, &after)?)?
                );
                return Ok(());
            }
            "--verify-preserved" => {
                let before: Value = serde_json::from_str(&args.next().context("missing BEFORE")?)?;
                let after: Value = serde_json::from_str(&args.next().context("missing AFTER")?)?;
                let launcher = PathBuf::from(args.next().context("missing LAUNCHER")?);
                ensure!(args.next().is_none(), "unexpected extra argument");
                println!(
                    "{}",
                    serde_json::to_string(&preserved_user_configuration(
                        &before, &after, &launcher
                    )?)?
                );
                return Ok(());
            }
            _ => bail!("unexpected argument: {first}"),
        }
    }
    require_hosted_windows()?;
    let root = repo_root();
    let work = root.join(".tmp/windows-official-codex");
    fs::create_dir_all(work.parent().unwrap())?;
    ensure!(!work.exists(), "acceptance work directory already exists");
    fs::create_dir(&work)?;
    windows_codex::run(&root, &work)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[test]
    fn native_menu_readiness_requires_exact_invokable_owned_file_menu() {
        let base_item = json!({
            "id": "application-menu-trigger-file-menu",
            "pidMatches": true,
            "type": "ControlType.MenuItem",
            "enabled": true,
            "offscreen": false,
            "patterns": ["ExpandCollapsePatternIdentifiers.Pattern"],
            "expandState": "Collapsed",
        });
        let window = json!({"selected": true, "visible": true, "menus": [base_item]});
        assert!(quit_menu_ready(std::slice::from_ref(&window)));

        for (field, val) in [
            ("id", json!("other-menu")),
            ("pidMatches", json!(false)),
            ("enabled", json!(false)),
            ("offscreen", json!(true)),
            ("expandState", json!("LeafNode")),
            ("patterns", json!([])),
        ] {
            let mut item = base_item.clone();
            item[field] = val;
            let w = json!({"selected": true, "visible": true, "menus": [item]});
            assert!(!quit_menu_ready(&[w]), "field={field}");
        }
        assert!(!quit_menu_ready(&[window.clone(), window.clone()]));
        assert!(!quit_menu_ready(&[
            json!({"selected": true, "visible": true, "menus": [base_item.clone(), base_item.clone()]})
        ]));
        let mut invoke_item = base_item;
        invoke_item["patterns"] = json!(["InvokePatternIdentifiers.Pattern"]);
        invoke_item["expandState"] = json!("LeafNode");
        assert!(quit_menu_ready(&[
            json!({"selected": true, "visible": true, "menus": [invoke_item]})
        ]));
    }

    struct FakeReleaseRunner {
        release_json: String,
        payload: Vec<u8>,
        signature_ok: bool,
        downloads: RefCell<usize>,
    }

    impl Runner for FakeReleaseRunner {
        fn check_output(
            &self,
            program: &str,
            _args: &[String],
            _cwd: Option<&Path>,
        ) -> Result<String> {
            if program == "gh" {
                return Ok(self.release_json.clone());
            }
            if program == "node" {
                ensure!(self.signature_ok, "invalid signature");
                return Ok("{}".into());
            }
            bail!("unexpected program {program}")
        }

        fn run_status(&self, program: &str, args: &[String], _cwd: Option<&Path>) -> Result<()> {
            ensure!(program == "gh", "unexpected run_status {program}");
            *self.downloads.borrow_mut() += 1;
            let dir_idx = args.iter().position(|a| a == "--dir").unwrap() + 1;
            let name_idx = args.iter().position(|a| a == "--pattern").unwrap() + 1;
            fs::write(
                Path::new(&args[dir_idx]).join(&args[name_idx]),
                &self.payload,
            )?;
            Ok(())
        }

        fn run_installer(&self, _package: &Path, _destination: &Path) -> Result<()> {
            bail!("installer must not run")
        }
    }

    #[test]
    fn previous_installer_requires_exact_published_identity_and_bytes() -> Result<()> {
        let root = repo_root();
        let tmp = root.join(".tmp");
        fs::create_dir_all(&tmp)?;
        let name = format!("Codex-Mobile-Bridge-{BASELINE}-Windows-x64-Setup.exe");
        let payload = b"isolated installer fixture".to_vec();
        let base_asset = json!({
            "name": name,
            "state": "uploaded",
            "size": payload.len(),
            "digest": format!("sha256:{}", hex::encode(Sha256::digest(&payload))),
            "browser_download_url": format!("https://github.com/try2love/codex-mobile-bridge/releases/download/v{BASELINE}/{name}"),
        });

        for scenario in [
            "valid",
            "changed-bytes",
            "wrong-url",
            "missing-digest",
            "duplicate",
            "invalid-signature",
        ] {
            let folder = tempfile::tempdir_in(&tmp)?;
            let mut selected = base_asset.clone();
            if scenario == "wrong-url" {
                selected["browser_download_url"] = json!("https://example.invalid/installer.exe");
            } else if scenario == "missing-digest" {
                selected.as_object_mut().unwrap().remove("digest");
            }
            let assets = if scenario == "duplicate" {
                vec![selected.clone(), selected]
            } else {
                vec![selected]
            };
            let release = json!({
                "draft": false,
                "prerelease": true,
                "tag_name": format!("v{BASELINE}"),
                "assets": assets,
            });
            let runner = FakeReleaseRunner {
                release_json: release.to_string(),
                payload: if scenario == "changed-bytes" {
                    b"changed".to_vec()
                } else {
                    payload.clone()
                },
                signature_ok: scenario != "invalid-signature",
                downloads: RefCell::new(0),
            };
            let outcome = previous_gateway_with(folder.path(), &root, &runner, || Ok(()));
            if scenario == "valid" {
                assert_eq!(fs::read(outcome?)?, payload);
            } else {
                assert!(outcome.is_err(), "{scenario}");
            }
            if matches!(scenario, "wrong-url" | "missing-digest" | "duplicate") {
                assert_eq!(*runner.downloads.borrow(), 0, "{scenario}");
            }
        }
        Ok(())
    }

    #[test]
    fn runtime_references_and_bootstrap_additions_preserve_user_config() -> Result<()> {
        let root = repo_root();
        let launcher = root.join("fixture-runtime.exe");
        let before = json!({
            "model_provider": "isolated_acceptance",
            "mcp_servers": {
                "node_repl": {
                    "env": {
                        "CODEX_CLI_PATH": root.join("original-runtime.exe").to_string_lossy(),
                        "SKY_CUA_NATIVE_PIPE_DIRECTORY": r"\\.\pipe\codex-computer-use-00000000-0000-4000-8000-000000000001"
                    }
                }
            }
        });
        let mut after = before.clone();
        after["mcp_servers"]["node_repl"]["env"]["CODEX_CLI_PATH"] =
            json!(launcher.to_string_lossy());
        after["mcp_servers"]["node_repl"]["env"]["SKY_CUA_NATIVE_PIPE_DIRECTORY"] =
            json!(r"\\.\pipe\codex-computer-use-00000000-0000-4000-8000-000000000002");

        assert_eq!(
            preserved_user_configuration(&before, &after, &launcher)?.len(),
            2
        );

        for (field, bad) in [
            (
                "CODEX_CLI_PATH",
                root.join("unrelated.exe").to_string_lossy().into_owned(),
            ),
            (
                "SKY_CUA_NATIVE_PIPE_DIRECTORY",
                r"\\remote\pipe\unrelated".into(),
            ),
            (
                "SKY_CUA_NATIVE_PIPE_DIRECTORY",
                r"\\.\pipe\codex-computer-use-invalid".into(),
            ),
        ] {
            let mut invalid = after.clone();
            invalid["mcp_servers"]["node_repl"]["env"][field] = json!(bad);
            assert!(preserved_user_configuration(&before, &invalid, &launcher).is_err());
        }
        for bad_provider in [json!("other"), Value::Null] {
            let mut invalid = after.clone();
            invalid["model_provider"] = bad_provider;
            assert!(preserved_user_configuration(&before, &invalid, &launcher).is_err());
        }

        let boot_before = json!({
            "model_provider": "isolated_acceptance",
            "plugins": {"pdf@openai-primary-runtime": {"enabled": true}},
        });
        let boot_after = json!({
            "model_provider": "isolated_acceptance",
            "plugins": {"pdf@openai-primary-runtime": {"enabled": true}},
            "marketplaces": {"openai-primary-runtime": {"source_type": "local", "source": "fixture"}},
        });
        assert_eq!(
            native_bootstrap_additions(&boot_before, &boot_after)?,
            vec![
                "marketplaces.openai-primary-runtime.source",
                "marketplaces.openai-primary-runtime.source_type",
            ]
        );
        for invalid in [
            json!({"model_provider": "other"}),
            json!({"model_provider": "isolated_acceptance", "plugins": {"pdf@openai-primary-runtime": {"enabled": false}}}),
            json!({"model_provider": "isolated_acceptance", "plugins": {"pdf@openai-primary-runtime": {"enabled": true}}, "openai_base_url": "https://example.invalid"}),
            json!({"model_provider": "isolated_acceptance", "plugins": {"pdf@openai-primary-runtime": {"enabled": true}, "documents@openai-primary-runtime": {"enabled": false}}}),
        ] {
            assert!(native_bootstrap_additions(&boot_before, &invalid).is_err());
        }
        Ok(())
    }

    #[test]
    fn entry_guards_block_daily_non_windows_self_hosted_and_shell_metacharacters() {
        for (os, actions, runner) in [
            ("windows", Some(""), Some("")),
            ("windows", Some("true"), Some("self-hosted")),
            ("macos", Some("true"), Some("github-hosted")),
        ] {
            assert!(require_hosted_windows_with(os, actions, runner).is_err());
        }
        assert!(
            require_hosted_windows_with("windows", Some("true"), Some("github-hosted")).is_ok()
        );

        let runner = FakeReleaseRunner {
            release_json: "{}".into(),
            payload: Vec::new(),
            signature_ok: false,
            downloads: RefCell::new(0),
        };
        assert!(
            previous_gateway_with(Path::new("unused"), &repo_root(), &runner, || {
                require_hosted_windows_with("windows", None, None)
            })
            .is_err()
        );
        assert!(
            install_gateway_with(Path::new("fixture.exe"), Path::new("dest"), &runner, || {
                require_hosted_windows_with("windows", None, None)
            })
            .is_err()
        );

        for bad in ["unsafe&name", "unsafe%name", "unsafe\nname", "unsafe\"name"] {
            assert!(
                install_gateway_with(Path::new(bad), Path::new("dest"), &runner, || Ok(()))
                    .is_err()
            );
        }
    }
}
