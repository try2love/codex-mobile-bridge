//! Select PR checks from paths; unknown paths and non-PR runs keep full coverage.
mod ci_scope;

use anyhow::{Context, Result, bail};
use ci_scope::{append_utf8, changed_paths, repo_root};
use serde::Serialize;
use serde_json::Value;
use std::{collections::BTreeMap, env, path::Path, process::ExitCode};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Check {
    Backend,
    Ui,
    Frontend,
    Browser,
    Android,
    Ios,
    MobileUpdate,
}

const CHECKS: [(Check, &str, &str); 7] = [
    (Check::Backend, "backend", "test"),
    (Check::Ui, "ui", "ui-tests"),
    (Check::Frontend, "frontend", "frontend-tests"),
    (Check::Browser, "browser", "browser-tests"),
    (Check::Android, "android", "android-compile"),
    (Check::Ios, "ios", "ios-compile"),
    (Check::MobileUpdate, "mobile_update", "mobile-update-tests"),
];

const USAGE: &str = "Usage: ci-test-scope [--base SHA] [--head SHA] | ci-test-scope --verify-needs";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
struct CheckScope {
    backend: bool,
    ui: bool,
    frontend: bool,
    browser: bool,
    android: bool,
    ios: bool,
    mobile_update: bool,
}

impl CheckScope {
    const fn all() -> Self {
        Self {
            backend: true,
            ui: true,
            frontend: true,
            browser: true,
            android: true,
            ios: true,
            mobile_update: true,
        }
    }

    const fn get(self, check: Check) -> bool {
        match check {
            Check::Backend => self.backend,
            Check::Ui => self.ui,
            Check::Frontend => self.frontend,
            Check::Browser => self.browser,
            Check::Android => self.android,
            Check::Ios => self.ios,
            Check::MobileUpdate => self.mobile_update,
        }
    }

    fn set(&mut self, check: Check) {
        match check {
            Check::Backend => self.backend = true,
            Check::Ui => self.ui = true,
            Check::Frontend => self.frontend = true,
            Check::Browser => self.browser = true,
            Check::Android => self.android = true,
            Check::Ios => self.ios = true,
            Check::MobileUpdate => self.mobile_update = true,
        }
    }

    fn set_all(&mut self) {
        *self = Self::all();
    }

    fn entries(self) -> [(&'static str, bool); 7] {
        CHECKS.map(|(check, key, _)| (key, self.get(check)))
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Action {
    Help,
    Select {
        base: Option<String>,
        head: Option<String>,
    },
    VerifyNeeds,
}

fn parse_args<I>(args: I) -> Result<Action>
where
    I: IntoIterator<Item = String>,
{
    let mut base = None;
    let mut head = None;
    let mut verify_needs = false;
    let mut iter = args.into_iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "-h" | "--help" => return Ok(Action::Help),
            "--verify-needs" => verify_needs = true,
            "--base" => {
                base = Some(
                    iter.next()
                        .ok_or_else(|| anyhow::anyhow!("missing value for --base\n{USAGE}"))?,
                );
            }
            "--head" => {
                head = Some(
                    iter.next()
                        .ok_or_else(|| anyhow::anyhow!("missing value for --head\n{USAGE}"))?,
                );
            }
            _ if arg.starts_with("--base=") => {
                base = Some(arg["--base=".len()..].to_owned());
            }
            _ if arg.starts_with("--head=") => {
                head = Some(arg["--head=".len()..].to_owned());
            }
            _ => bail!("unexpected argument: {arg}\n{USAGE}"),
        }
    }
    if verify_needs {
        if base.is_some() || head.is_some() {
            bail!("--verify-needs cannot be combined with --base or --head\n{USAGE}");
        }
        return Ok(Action::VerifyNeeds);
    }
    Ok(Action::Select { base, head })
}

fn select_checks<I, S>(paths: I, full: bool) -> CheckScope
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut selected = if full {
        CheckScope::all()
    } else {
        CheckScope::default()
    };
    for raw in paths {
        let path = raw.as_ref();
        if path.is_empty() {
            continue;
        }
        if path.ends_with(".md")
            && (path.starts_with("docs/")
                || path.starts_with(".agents/notes/")
                || !path.contains('/'))
        {
            continue;
        }
        if path == "Cargo.toml" || path == "Cargo.lock" || path.starts_with("rust/") {
            selected.set_all();
        } else if path.starts_with("web/") {
            selected.set(Check::Ui);
            selected.set(Check::Browser);
            if !path.ends_with(".css") {
                selected.set(Check::Frontend);
            }
            if path.starts_with("web/client-icons/")
                || (path.starts_with("web/hosts/") && path.ends_with(".js"))
            {
                selected.set(Check::Android);
                selected.set(Check::Ios);
            } else if !(path.ends_with(".css") || path.ends_with(".js") || path.ends_with(".html"))
            {
                selected.set_all(); // Resource manifests and new asset types.
            }
        } else if path.starts_with("desktop/") {
            selected.set(Check::Frontend);
            if !(path.ends_with(".css") || path.ends_with(".html")) {
                selected.set(Check::Backend); // IPC, packaging and runtime contracts.
            }
        } else if path.starts_with("mobile/android/") {
            selected.set(Check::Frontend);
            selected.set(Check::Android);
            selected.set(Check::MobileUpdate);
        } else if path.starts_with("mobile/ios/") {
            selected.set(Check::Frontend);
            selected.set(Check::Ios);
            selected.set(Check::MobileUpdate);
        } else if path.starts_with("mobile/") {
            selected.set(Check::Frontend);
            selected.set(Check::Browser);
            selected.set(Check::Android);
            selected.set(Check::Ios);
            selected.set(Check::MobileUpdate);
        } else if path.starts_with("bridge/") {
            selected.set(Check::Backend);
            if !path.starts_with("bridge/platforms/") {
                selected.set(Check::Frontend);
                selected.set(Check::Browser);
            }
        } else if path.starts_with("tests/browser/") {
            selected.set(Check::Browser);
        } else if path.starts_with("tests/")
            && (path.ends_with(".test.cjs")
                || path.ends_with(".test.js")
                || path.ends_with(".test.mjs"))
        {
            selected.set(Check::Frontend);
        } else if path.starts_with("tests/test_mobile")
            || path.starts_with("tests/test_ios")
            || path.starts_with("tests/test_android")
        {
            selected.set_all();
        } else if path.starts_with("tests/") && path.ends_with(".py") {
            selected.set(Check::Backend);
        } else {
            selected.set_all(); // CI, dependencies, scripts, contracts, unknowns.
        }
    }
    selected
}

/// Selected jobs must succeed; backend keeps required matrix sentinels.
fn verify_results(scope: &CheckScope, results: &BTreeMap<String, Option<String>>) -> Result<()> {
    for (check, key, _) in CHECKS {
        let expected = if scope.get(check) || check == Check::Backend {
            "success"
        } else {
            "skipped"
        };
        let actual = results.get(key).and_then(Option::as_deref);
        if actual != Some(expected) {
            bail!(
                "{key}: expected {expected}, got {}",
                actual.unwrap_or("None")
            );
        }
    }
    Ok(())
}

fn verify_needs_json(raw_json: &str) -> Result<()> {
    let parsed: Value = serde_json::from_str(raw_json).context("invalid NEEDS_JSON")?;
    let needs = parsed
        .as_object()
        .ok_or_else(|| anyhow::anyhow!("NEEDS_JSON must be a JSON object"))?;
    let change_scope = needs
        .get("change-scope")
        .and_then(Value::as_object)
        .ok_or_else(|| anyhow::anyhow!("Missing change-scope in NEEDS_JSON"))?;
    if change_scope.get("result").and_then(Value::as_str) != Some("success") {
        bail!("Change classification failed");
    }
    let outputs = change_scope
        .get("outputs")
        .and_then(Value::as_object)
        .ok_or_else(|| anyhow::anyhow!("Missing or invalid check selection"))?;

    let mut scope = CheckScope::default();
    for (check, key, _) in CHECKS {
        match outputs.get(key).and_then(Value::as_str) {
            Some("true") => scope.set(check),
            Some("false") => {}
            _ => bail!("Missing or invalid check selection"),
        }
    }

    let mut results = BTreeMap::new();
    for (_, key, job_name) in CHECKS {
        let job = needs
            .get(job_name)
            .and_then(Value::as_object)
            .ok_or_else(|| anyhow::anyhow!("Missing job {job_name} in NEEDS_JSON"))?;
        let result_value = job
            .get("result")
            .ok_or_else(|| anyhow::anyhow!("Missing result for job {job_name}"))?;
        let result_str = match result_value {
            Value::String(text) => Some(text.clone()),
            Value::Null => None,
            _ => bail!("Invalid non-string result for job {job_name}"),
        };
        results.insert(key.to_owned(), result_str);
    }

    verify_results(&scope, &results)
}

fn format_github_outputs(scope: CheckScope) -> String {
    let mut output = String::new();
    for (key, enabled) in scope.entries() {
        output.push_str(key);
        output.push('=');
        output.push_str(if enabled { "true" } else { "false" });
        output.push('\n');
    }
    output
}

fn format_step_summary(scope: CheckScope) -> String {
    let lines: Vec<String> = scope
        .entries()
        .into_iter()
        .map(|(key, enabled)| {
            format!(
                "- {key}: {}",
                if enabled { "run" } else { "skip (unaffected)" }
            )
        })
        .collect();
    format!("## Selected checks\n\n{}\n", lines.join("\n"))
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("ci-test-scope: {error:#}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<()> {
    match parse_args(env::args().skip(1))? {
        Action::Help => {
            println!("{USAGE}");
            Ok(())
        }
        Action::VerifyNeeds => {
            let raw = env::var("NEEDS_JSON").context("NEEDS_JSON is required")?;
            verify_needs_json(&raw)
        }
        Action::Select { base, head } => {
            let base = base.or_else(|| env::var("BASE_SHA").ok());
            let head = match head {
                Some(value) => value,
                None => env::var("HEAD_SHA").context("HEAD_SHA is required")?,
            };
            let paths = changed_paths(&repo_root(), base.as_deref(), &head)?;
            let full = env::var("EVENT_NAME").ok().as_deref() != Some("pull_request");
            let scope = select_checks(&paths, full);
            println!("{}", serde_json::to_string_pretty(&scope)?);
            if let Some(output_path) =
                env::var_os("GITHUB_OUTPUT").filter(|value| !value.is_empty())
            {
                append_utf8(Path::new(&output_path), &format_github_outputs(scope))?;
            }
            if let Some(summary_path) =
                env::var_os("GITHUB_STEP_SUMMARY").filter(|value| !value.is_empty())
            {
                append_utf8(Path::new(&summary_path), &format_step_summary(scope))?;
            }
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::fs;

    #[test]
    fn styles_skip_backend_and_native_builds() {
        for path in ["web/features/chat/chat.css", "web/hosts/mobile.css"] {
            let checks = select_checks([path], false);
            assert!(checks.ui, "{path} should select ui");
            assert!(checks.browser, "{path} should select browser");
            for (check, name) in [
                (Check::Backend, "backend"),
                (Check::Frontend, "frontend"),
                (Check::Android, "android"),
                (Check::Ios, "ios"),
                (Check::MobileUpdate, "mobile_update"),
            ] {
                assert!(
                    !checks.get(check),
                    "expected {name}=false for style-only path {path}"
                );
            }
        }
    }

    #[test]
    fn platform_builds_and_combined_changes() {
        let checks = select_checks(["mobile/android/src/Main.java", "README.md"], false);
        assert!(checks.android);
        assert!(checks.frontend);
        assert!(checks.mobile_update);
        assert!(!checks.ios);
        assert!(!checks.backend);

        let checks = select_checks(["mobile/ios/App.swift", "bridge/api/httpd.py"], false);
        assert!(checks.ios);
        assert!(checks.backend);
        assert!(checks.browser);
        assert!(checks.frontend);
        assert!(checks.mobile_update);
        assert!(!checks.android);

        let platform_only = select_checks(["bridge/platforms/windows/wsl.py"], false);
        assert!(platform_only.backend);
        assert!(!platform_only.frontend);
        assert!(!platform_only.browser);

        let desktop_style =
            select_checks(["desktop/shell/layout.css", "desktop/index.html"], false);
        assert!(desktop_style.frontend);
        assert!(!desktop_style.backend);

        let desktop_js = select_checks(["desktop/main.cjs"], false);
        assert!(desktop_js.frontend);
        assert!(desktop_js.backend);

        let host_js = select_checks(["web/hosts/mobile.js"], false);
        assert!(
            host_js.ui && host_js.browser && host_js.frontend && host_js.android && host_js.ios
        );
        assert!(!host_js.backend && !host_js.mobile_update);

        let icons = select_checks(["web/client-icons/codex.svg"], false);
        assert!(icons.ui && icons.browser && icons.frontend && icons.android && icons.ios);
        assert!(!icons.backend && !icons.mobile_update);

        let shared_mobile = select_checks(["mobile/shared/web/mobile-clipboard.js"], false);
        assert!(
            shared_mobile.frontend
                && shared_mobile.browser
                && shared_mobile.android
                && shared_mobile.ios
                && shared_mobile.mobile_update
        );
        assert!(!shared_mobile.backend && !shared_mobile.ui);

        let test_routes = select_checks(["tests/browser/chat.spec.cjs"], false);
        assert!(test_routes.browser && !test_routes.frontend && !test_routes.backend);

        let node_test = select_checks(["tests/layouts.test.cjs"], false);
        assert!(node_test.frontend && !node_test.backend && !node_test.browser);

        let py_test = select_checks(["tests/test_store.py"], false);
        assert!(py_test.backend && !py_test.frontend && !py_test.browser);

        let mobile_py_test = select_checks(["tests/test_mobile_ios_build.py"], false);
        assert_eq!(mobile_py_test, CheckScope::all());
    }

    #[test]
    fn unknown_dependencies_rust_workspace_ci_and_non_pr_keep_full_coverage() {
        for path in [
            "new-source/file.xyz",
            "package-lock.json",
            ".github/workflows/tests.yml",
            "scripts/ci-test-scope.py",
            "docs/architecture/dependency-exceptions.json",
            "new-source/template.md",
            "web/assets.json",
            "Cargo.toml",
            "Cargo.lock",
            "rust/tools/src/bin/ci-test-scope.rs",
            "rust/desktop/src/main.rs",
            "rust/README.md",
        ] {
            assert_eq!(
                select_checks([path], false),
                CheckScope::all(),
                "expected full check coverage for {path}"
            );
        }
        assert_eq!(select_checks(["README.md"], true), CheckScope::all());
        assert_eq!(
            select_checks(
                [
                    "README.md",
                    "docs/linux-rust.md",
                    ".agents/notes/implemented/process/2026-11-09-pr-check-selection.md",
                ],
                false
            ),
            CheckScope::default()
        );
    }

    #[test]
    fn gate_rejects_failed_cancelled_or_skipped_selected_jobs() {
        let selected = select_checks(["web/chat.css"], false);
        let results: BTreeMap<String, Option<String>> = CHECKS
            .into_iter()
            .map(|(check, key, _)| {
                let state = if selected.get(check) || check == Check::Backend {
                    "success"
                } else {
                    "skipped"
                };
                (key.to_owned(), Some(state.to_owned()))
            })
            .collect();

        verify_results(&selected, &results).expect("valid results should pass");

        for state in [
            Some("failure".to_owned()),
            Some("cancelled".to_owned()),
            Some("skipped".to_owned()),
            None,
        ] {
            let mut mutated = results.clone();
            mutated.insert("browser".to_owned(), state.clone());
            assert!(
                verify_results(&selected, &mutated).is_err(),
                "browser={state:?} must be rejected"
            );
        }

        let mut unexpected_run = results.clone();
        unexpected_run.insert("ios".to_owned(), Some("success".to_owned()));
        assert!(
            verify_results(&selected, &unexpected_run).is_err(),
            "unselected ios=success must be rejected"
        );

        let mut skipped_sentinel = results;
        skipped_sentinel.insert("backend".to_owned(), Some("skipped".to_owned()));
        assert!(
            verify_results(&selected, &skipped_sentinel).is_err(),
            "backend matrix sentinel must not be skipped"
        );
    }

    #[test]
    fn actual_workflow_gate_rejects_invalid_or_missing_scope() {
        let workflow = fs::read_to_string(repo_root().join(".github/workflows/tests.yml"))
            .expect("read tests.yml")
            .replace("\r\n", "\n");

        let change_scope_job = workflow
            .split("  change-scope:\n")
            .nth(1)
            .expect("change-scope job present")
            .split("\n  android-compile:\n")
            .next()
            .expect("android-compile boundary");
        assert!(
            change_scope_job
                .contains("run: cargo run --locked --quiet -p bridge-tools --bin ci-test-scope")
        );
        assert!(!change_scope_job.contains("python"));
        for (_, key, _) in CHECKS {
            assert!(
                change_scope_job.contains(&format!("{key}: ${{{{ steps.scope.outputs.{key} }}}}")),
                "change-scope must expose output {key}"
            );
        }

        let desktop_tests_job = workflow
            .split("  desktop-tests:\n")
            .nth(1)
            .expect("desktop-tests job present")
            .split("\n  cloud-transport:\n")
            .next()
            .expect("cloud-transport boundary");
        assert!(desktop_tests_job.contains(
            "needs: [change-scope, test, ui-tests, frontend-tests, browser-tests, android-compile, ios-compile, mobile-update-tests]"
        ));
        assert!(desktop_tests_job.contains("if: always() && inputs.cloud_transport_only != true"));
        assert!(desktop_tests_job.contains("NEEDS_JSON: ${{ toJSON(needs) }}"));
        assert!(desktop_tests_job.contains(
            "run: cargo run --locked --quiet -p bridge-tools --bin ci-test-scope -- --verify-needs"
        ));
        assert!(
            !desktop_tests_job.contains("python"),
            "desktop-tests must not rely on inline python"
        );

        let mut needs = serde_json::Map::new();
        let mut outputs = serde_json::Map::new();
        for (_, key, job) in CHECKS {
            outputs.insert(key.to_owned(), json!("false"));
            let initial_result = if job == "test" { "success" } else { "skipped" };
            needs.insert(job.to_owned(), json!({ "result": initial_result }));
        }
        needs.insert(
            "change-scope".to_owned(),
            json!({ "result": "success", "outputs": outputs }),
        );

        let run_gate = |payload: &serde_json::Map<String, Value>| -> Result<()> {
            verify_needs_json(&Value::Object(payload.clone()).to_string())
        };

        run_gate(&needs).expect("unaffected PR with backend sentinel should pass");

        needs["change-scope"]["outputs"]["browser"] = json!("true");
        assert!(
            run_gate(&needs).is_err(),
            "selected browser check with skipped job must fail"
        );

        needs["browser-tests"]["result"] = json!("success");
        run_gate(&needs).expect("selected browser check with succeeded job should pass");

        needs["change-scope"]["outputs"]["browser"] = json!("");
        let err = run_gate(&needs).expect_err("empty check selection must fail");
        assert!(
            err.to_string()
                .contains("Missing or invalid check selection")
        );

        needs["change-scope"]["result"] = json!("failure");
        let err = run_gate(&needs).expect_err("failed change-scope must fail");
        assert!(err.to_string().contains("Change classification failed"));
    }

    #[test]
    fn required_backend_names_keep_matrix_but_skip_every_test_step() {
        let workflow = fs::read_to_string(repo_root().join(".github/workflows/tests.yml"))
            .expect("read tests.yml")
            .replace("\r\n", "\n");
        let backend = workflow
            .split("  test:\n")
            .nth(1)
            .expect("test job present")
            .split("  ui-tests:")
            .next()
            .expect("ui-tests job present");
        assert!(backend.contains("if: always()"));
        assert!(backend.contains(
            "outputs.backend == 'true' && (matrix.os == 'macos-latest' && 'macos-15-intel' || matrix.os) || 'ubuntu-24.04'"
        ));
        assert!(backend.contains("os: [windows-latest, ubuntu-24.04]"));
        assert!(backend.contains(
            "name: test (${{ matrix.os == 'ubuntu-24.04' && 'ubuntu-latest' || matrix.os }}, ${{ matrix.python }})"
        ));
        assert!(backend.contains("python: ['3.9', '3.13']"));

        let steps_section = backend
            .split("    steps:\n")
            .nth(1)
            .expect("test steps present");
        let steps: Vec<&str> = steps_section.split("      - ").skip(2).collect();
        assert!(
            steps.len() > 4,
            "expected >4 gated backend steps, got {}",
            steps.len()
        );
        for step in steps {
            assert!(
                step.contains("if: needs.change-scope.outputs.backend == 'true'"),
                "backend step missing change-scope guard:\n{step}"
            );
        }
    }

    #[test]
    fn formats_github_outputs_and_step_summary() {
        let scope = select_checks(["web/features/chat/chat.css"], false);
        assert_eq!(
            format_github_outputs(scope),
            "backend=false\nui=true\nfrontend=false\nbrowser=true\nandroid=false\nios=false\nmobile_update=false\n"
        );
        assert_eq!(
            format_step_summary(scope),
            "## Selected checks\n\n- backend: skip (unaffected)\n- ui: run\n- frontend: skip (unaffected)\n- browser: run\n- android: skip (unaffected)\n- ios: skip (unaffected)\n- mobile_update: skip (unaffected)\n"
        );
    }
}
