//! Select native compile checks from changed paths, including removed files.
mod ci_scope;

use anyhow::{Result, bail};
use ci_scope::{append_utf8, changed_paths, repo_root};
use std::{env, path::Path, process::ExitCode};

const FILES: &[&str] = &[
    "Cargo.toml",
    "Cargo.lock",
    "package.json",
    "package-lock.json",
    ".github/workflows/tests.yml",
    ".github/workflows/mobile.yml",
    "scripts/ci-mobile-scope.py",
    "scripts/ci-android-build.sh",
    "tests/test_mobile_ios_build.py",
];

const PREFIXES: &[&str] = &[
    "mobile/",
    "web/hosts/",
    "web/client-icons/",
    "scripts/build-mobile-",
    "rust/",
];

const USAGE: &str = "Usage: ci-mobile-scope [--base SHA] [--head SHA]";

#[derive(Debug, PartialEq, Eq)]
enum Action {
    Help,
    Run { base: String, head: String },
}

fn needs_mobile<I, S>(paths: I) -> bool
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    paths.into_iter().any(|raw| {
        let path = raw.as_ref();
        !path.is_empty()
            && (FILES.contains(&path) || PREFIXES.iter().any(|prefix| path.starts_with(prefix)))
    })
}

fn parse_args<I>(args: I, default_base: String, default_head: String) -> Result<Action>
where
    I: IntoIterator<Item = String>,
{
    let mut base = default_base;
    let mut head = default_head;
    let mut iter = args.into_iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "-h" | "--help" => return Ok(Action::Help),
            "--base" => {
                base = iter
                    .next()
                    .ok_or_else(|| anyhow::anyhow!("missing value for --base\n{USAGE}"))?;
            }
            "--head" => {
                head = iter
                    .next()
                    .ok_or_else(|| anyhow::anyhow!("missing value for --head\n{USAGE}"))?;
            }
            _ if arg.starts_with("--base=") => {
                base = arg["--base=".len()..].to_owned();
            }
            _ if arg.starts_with("--head=") => {
                head = arg["--head=".len()..].to_owned();
            }
            _ => bail!("unexpected argument: {arg}\n{USAGE}"),
        }
    }
    Ok(Action::Run { base, head })
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("ci-mobile-scope: {error:#}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<()> {
    let action = parse_args(
        env::args().skip(1),
        env::var("BASE_SHA").unwrap_or_default(),
        env::var("HEAD_SHA").unwrap_or_default(),
    )?;
    let Action::Run { base, head } = action else {
        println!("{USAGE}");
        return Ok(());
    };
    let paths = changed_paths(&repo_root(), Some(&base), &head)?;
    let value = if needs_mobile(&paths) {
        "true"
    } else {
        "false"
    };
    println!("mobile={value}");
    if let Some(output_path) = env::var_os("GITHUB_OUTPUT").filter(|value| !value.is_empty()) {
        append_utf8(Path::new(&output_path), &format!("mobile={value}\n"))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, process::Command};

    #[test]
    fn shared_resources_rust_workspace_and_ci_changes_require_native_compilation() {
        for path in [
            "mobile/shared/web/mobile-clipboard.js",
            "mobile/android/src/Example.java",
            "web/hosts/mobile.css",
            "web/client-icons/codex.svg",
            "scripts/build-mobile-ios.py",
            "scripts/ci-android-build.sh",
            "scripts/ci-mobile-scope.py",
            "tests/test_mobile_ios_build.py",
            ".github/workflows/tests.yml",
            ".github/workflows/mobile.yml",
            "package.json",
            "package-lock.json",
            "Cargo.toml",
            "Cargo.lock",
            "rust/tools/src/bin/ci-mobile-scope.rs",
            "rust/tools/src/ios_tests/mod.rs",
        ] {
            assert!(needs_mobile([path]), "expected mobile=true for {path}");
        }
        assert!(!needs_mobile([
            "README.md",
            "bridge/features/accounts/accounts.py",
            "mobile-guide.md",
            "docs/mobile.md",
        ]));
    }

    #[test]
    fn deleting_or_renaming_native_source_still_requires_compile() {
        let tmp_parent = repo_root().join(".tmp");
        fs::create_dir_all(&tmp_parent).expect("create .tmp");
        let temp = tempfile::Builder::new()
            .prefix("ci-mobile-scope-")
            .tempdir_in(&tmp_parent)
            .expect("create temp git repo");
        let root = temp.path();

        let git = |args: &[&str]| -> String {
            let output = Command::new("git")
                .args(args)
                .current_dir(root)
                .output()
                .expect("spawn git");
            assert!(
                output.status.success(),
                "git {:?} failed: {}",
                args,
                String::from_utf8_lossy(&output.stderr)
            );
            String::from_utf8(output.stdout)
                .expect("utf8 git output")
                .trim()
                .to_owned()
        };

        git(&["init"]);
        git(&["config", "user.name", "Synthetic CI test"]);
        git(&["config", "user.email", "fixture@example.invalid"]);
        fs::create_dir_all(root.join("mobile")).expect("create mobile dir");
        fs::write(root.join("mobile/native.txt"), "fixture").expect("write fixture");
        git(&["add", "."]);
        git(&["commit", "-m", "fixture base"]);
        let base = git(&["rev-parse", "HEAD"]);

        fs::rename(root.join("mobile/native.txt"), root.join("retired.txt"))
            .expect("rename fixture");
        git(&["add", "-A"]);
        git(&["commit", "-m", "fixture rename"]);
        let head = git(&["rev-parse", "HEAD"]);

        assert!(needs_mobile(
            changed_paths(root, Some(&base), &head).expect("diff base..head")
        ));
        assert!(needs_mobile(
            changed_paths(root, Some(&"0".repeat(40)), &base).expect("ls-tree zero base")
        ));
        assert!(needs_mobile(
            changed_paths(root, Some(""), &base).expect("ls-tree empty base")
        ));
        assert!(needs_mobile(
            changed_paths(root, None, &base).expect("ls-tree missing base")
        ));
        assert!(!needs_mobile(
            changed_paths(root, Some(&head), &head).expect("empty diff head..head")
        ));

        let err = changed_paths(root, Some(&base), "--not-a-commit")
            .expect_err("invalid head commit must fail");
        assert!(
            err.to_string().contains("Expected an exact head commit"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn cli_arguments_override_env_and_append_github_output() {
        let parsed = parse_args(
            [
                "--base".to_owned(),
                "a".repeat(40),
                format!("--head={}", "b".repeat(40)),
            ],
            String::new(),
            String::new(),
        )
        .expect("parse args");
        assert_eq!(
            parsed,
            Action::Run {
                base: "a".repeat(40),
                head: "b".repeat(40),
            }
        );
        assert!(parse_args(["--unknown".to_owned()], String::new(), String::new()).is_err());

        let tmp_parent = repo_root().join(".tmp");
        fs::create_dir_all(&tmp_parent).expect("create .tmp");
        let temp = tempfile::Builder::new()
            .prefix("ci-mobile-output-")
            .tempdir_in(&tmp_parent)
            .expect("create temp dir");
        let output_file = temp.path().join("github-output.txt");
        append_utf8(&output_file, "mobile=true\n").expect("write output");
        assert_eq!(
            fs::read_to_string(&output_file).expect("read output"),
            "mobile=true\n"
        );
    }
}
