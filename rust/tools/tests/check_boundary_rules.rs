#[path = "../src/bin/check_boundaries/mod.rs"]
mod check_boundaries;

use anyhow::Result;
use check_boundaries::{
    parser::{dependencies, parse_module},
    rules::{self, check, read_exceptions, resolve_relative, rule_for},
};
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn collect_all_py_files(dir: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
    if !dir.try_exists()? {
        return Ok(());
    }
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if entry.file_type()?.is_dir() {
            collect_all_py_files(&path, out)?;
        } else if path.extension().is_some_and(|e| e == "py") {
            out.push(path);
        }
    }
    Ok(())
}

#[test]
fn test_repository_has_no_new_or_obsolete_exceptions() -> Result<()> {
    let root = repo_root();
    let exceptions = read_exceptions(&root)?;
    let errors = check(&root, &exceptions, dependencies)?;
    assert!(
        errors.is_empty(),
        "module boundary check failed:\n{}",
        errors.join("\n")
    );
    Ok(())
}

#[test]
fn test_relative_alias_and_literal_dynamic_imports_are_checked() -> Result<()> {
    let source = r#"from ...app.lifecycle import private_json as write
from ... import features
import bridge.api.httpd as routes
import importlib as loader
from importlib import import_module as load
loader.import_module("bridge.clients.codex.ipc")
load("...app.service", package=__package__)
__import__("bridge.features.sessions")
"#;
    let found: BTreeSet<String> = dependencies(source, "bridge.platforms.windows")?
        .into_iter()
        .map(|(_, dep)| dep)
        .collect();
    for expected in [
        "bridge.app.lifecycle.private_json",
        "bridge.features",
        "bridge.api.httpd",
        "bridge.clients.codex.ipc",
        "bridge.app.service",
        "bridge.features.sessions",
    ] {
        assert!(
            found.contains(expected),
            "missing dependency {expected} in {found:?}"
        );
    }
    for dep in found.iter().filter(|dep| dep.starts_with("bridge.")) {
        assert!(
            rule_for("bridge.platforms.windows.fixture", dep).is_some(),
            "expected rule violation for {dep}"
        );
    }
    Ok(())
}

#[test]
fn test_cross_provider_is_rejected_but_common_platform_dependencies_are_allowed() -> Result<()> {
    for layer in ["app", "api", "features", "clients"] {
        assert_eq!(
            rule_for(
                "bridge.platforms.windows.fixture",
                &format!("bridge.{layer}.example")
            ),
            Some("platform-upward")
        );
    }
    for layer in ["features", "clients"] {
        for target in ["app", "api"] {
            assert_eq!(
                rule_for(
                    &format!("bridge.{layer}.fixture"),
                    &format!("bridge.{target}.example")
                ),
                Some("implementation-upward")
            );
        }
    }
    assert_eq!(
        rule_for("bridge.clients.claude.adapter", "bridge.clients.codex.ipc"),
        Some("provider-peer")
    );
    assert_eq!(
        rule_for(
            "bridge.clients.codex.adapter",
            "bridge.clients.deepseek.adapter"
        ),
        Some("provider-peer")
    );
    assert_eq!(
        rule_for("bridge.clients.claude.adapter", "bridge.clients.claude.ipc"),
        None
    );
    assert_eq!(
        rule_for("bridge.clients.claude.adapter", "bridge.clients.shared"),
        None
    );
    assert_eq!(
        rule_for(
            "bridge.clients.claude.adapter",
            "bridge.platforms.macos.claude"
        ),
        None
    );
    assert_eq!(
        rule_for("bridge.app.service", "bridge.clients.codex.ipc"),
        None
    );
    assert_eq!(
        resolve_relative("...app.service", "bridge.platforms.windows")?,
        "bridge.app.service"
    );
    assert_eq!(
        resolve_relative("...", "bridge.platforms.windows")?,
        "bridge"
    );
    assert!(resolve_relative("....app", "bridge.platforms.windows").is_err());
    Ok(())
}

#[test]
fn test_new_edge_fails_and_removed_exception_must_be_deleted() -> Result<()> {
    let root_repo = repo_root();
    let scratch = root_repo.join(".tmp");
    fs::create_dir_all(&scratch)?;
    let directory = tempfile::tempdir_in(scratch)?;
    let root = directory.path();
    let file = "bridge/platforms/macos/example.py";
    let source = root.join(file);
    fs::create_dir_all(source.parent().unwrap())?;
    fs::write(&source, "from ...app import service\n")?;
    assert_eq!(
        check(root, &[], dependencies)?,
        [format!("{file}:1: platform-upward: bridge.app.service")]
    );
    let row = serde_json::json!({
        "file": file,
        "dependency": "bridge.app.service",
        "rule": "platform-upward",
        "reason": "Synthetic fixture only"
    });
    let exceptions_path = root.join("docs/architecture/dependency-exceptions.json");
    fs::create_dir_all(exceptions_path.parent().unwrap())?;
    fs::write(&exceptions_path, serde_json::to_vec(&[&row])?)?;
    let allowed = rules::read_exceptions(root)?;
    assert!(check(root, &allowed, dependencies)?.is_empty());

    fs::write(&source, "import os\n")?;
    let obsolete = check(root, &allowed, dependencies)?;
    assert_eq!(obsolete.len(), 1);
    assert!(obsolete[0].contains("obsolete exception"));

    fs::write(&exceptions_path, serde_json::to_vec(&[&row, &row])?)?;
    assert!(check(root, &rules::read_exceptions(root)?, dependencies).is_err());

    let mut blank = row;
    blank["reason"] = serde_json::json!(" \t");
    fs::write(&exceptions_path, serde_json::to_vec(&[blank])?)?;
    assert!(check(root, &rules::read_exceptions(root)?, dependencies).is_err());
    Ok(())
}

#[test]
fn test_nested_fstring_multiline_and_syntax_errors_are_strict() -> Result<()> {
    let source = r#"
import importlib as loader
from importlib import (
    import_module as load,
)

def outer(x = load("bridge.app.desktop")):
    msg = f"value={loader.import_module('bridge.api.httpd')}"
    items = [__import__("bridge." "features") for _ in range(1)]
    raw_ignored = f"bridge.{x}"
    bytes_ignored = __import__(b"bridge.clients.codex.ipc")
    fake_string = 'import bridge.clients.claude.adapter'
    # import bridge.clients.deepseek.adapter
    return msg, items, raw_ignored, bytes_ignored, fake_string
"#;
    let deps = dependencies(source, "bridge.platforms.linux")?;
    assert_eq!(
        deps,
        vec![
            (2, "importlib".to_owned()),
            (3, "importlib.import_module".to_owned()),
            (7, "bridge.app.desktop".to_owned()),
            (8, "bridge.api.httpd".to_owned()),
            (9, "bridge.features".to_owned()),
        ]
    );

    for invalid in [
        "def broken(:\n    pass\n",
        "from ....beyond import x\n",
        "if True:\n    a = 1\n  b = 2\n",
        "'unterminated\n",
    ] {
        assert!(
            dependencies(invalid, "bridge.platforms").is_err(),
            "invalid Python must fail closed: {invalid:?}"
        );
    }
    Ok(())
}

#[test]
fn test_parses_every_python_file_in_repository_without_error() -> Result<()> {
    let root = repo_root();
    let mut files = Vec::new();
    for dir in ["bridge", "scripts", "tests"] {
        collect_all_py_files(&root.join(dir), &mut files)?;
    }
    files.sort();
    for path in files {
        let Ok(source) = fs::read_to_string(&path) else {
            continue;
        };
        parse_module(&source).map_err(|err| anyhow::anyhow!("{}: {err}", path.display()))?;
    }
    Ok(())
}
