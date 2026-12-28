use anyhow::{Context, Result, bail};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

#[derive(Debug, Eq, Ord, PartialEq, PartialOrd)]
struct Edge {
    file: String,
    dependency: String,
    rule: String,
}

#[derive(Deserialize)]
pub struct Exception {
    file: String,
    dependency: String,
    rule: String,
    reason: String,
}

pub type Dependency = (usize, String);

pub fn read_exceptions(root: &Path) -> Result<Vec<Exception>> {
    let path = root.join("docs/architecture/dependency-exceptions.json");
    let data = fs::read(&path).with_context(|| format!("read {}", path.display()))?;
    serde_json::from_slice(&data).with_context(|| format!("parse {}", path.display()))
}

pub fn resolve_relative(name: &str, package: &str) -> Result<String> {
    let level = name.bytes().take_while(|&byte| byte == b'.').count();
    if level == 0 {
        return Ok(name.to_owned());
    }
    let parts: Vec<_> = package.split('.').collect();
    if package.is_empty() || level > parts.len() {
        bail!("relative import {name:?} goes beyond top-level package {package:?}");
    }
    let base = parts[..parts.len() + 1 - level].join(".");
    let suffix = &name[level..];
    Ok(if suffix.is_empty() {
        base
    } else {
        format!("{base}.{suffix}")
    })
}

pub fn rule_for(source: &str, target: &str) -> Option<&'static str> {
    let mut src = source.split('.');
    let mut dst = target.split('.');
    if src.next() != Some("bridge") || dst.next() != Some("bridge") {
        return None;
    }
    match (src.next()?, dst.next()?) {
        ("platforms", "app" | "api" | "features" | "clients") => Some("platform-upward"),
        ("features" | "clients", "app" | "api") => Some("implementation-upward"),
        ("clients", "clients") => {
            let pair = (src.next()?, dst.next()?);
            let provider = |name| matches!(name, "codex" | "claude" | "deepseek");
            (pair.0 != pair.1 && provider(pair.0) && provider(pair.1)).then_some("provider-peer")
        }
        _ => None,
    }
}

fn python_files(directory: &Path, files: &mut Vec<PathBuf>) -> Result<()> {
    let entries =
        fs::read_dir(directory).with_context(|| format!("list {}", directory.display()))?;
    for entry in entries {
        let entry = entry?;
        let path = entry.path();
        // Like pathlib.rglob, do not traverse symbolic-link directories.
        if entry.file_type()?.is_dir() {
            python_files(&path, files)?;
        } else if path.extension().is_some_and(|ext| ext == "py") {
            files.push(path);
        }
    }
    Ok(())
}

pub fn check(
    root: &Path,
    exceptions: &[Exception],
    dependencies: impl Fn(&str, &str) -> Result<Vec<Dependency>>,
) -> Result<Vec<String>> {
    let mut allowed = BTreeSet::new();
    for row in exceptions {
        let edge = Edge {
            file: row.file.clone(),
            dependency: row.dependency.clone(),
            rule: row.rule.clone(),
        };
        if row.reason.trim().is_empty() || allowed.contains(&edge) {
            bail!("Each dependency exception needs a unique edge and a reason: {edge:?}");
        }
        allowed.insert(edge);
    }

    let mut files = Vec::new();
    let bridge = root.join("bridge");
    if bridge.try_exists()? {
        python_files(&bridge, &mut files)?;
    }
    let mut actual = BTreeMap::new();
    for path in files {
        let relative = path.strip_prefix(root)?;
        let file = relative
            .iter()
            .map(|part| part.to_str().context("non-UTF-8 Python path"))
            .collect::<Result<Vec<_>>>()?
            .join("/");
        let module = file
            .strip_suffix(".py")
            .expect("enumerated Python file")
            .replace('/', ".");
        let package = module
            .rsplit_once('.')
            .context("Python file has no package")?
            .0;
        let source = fs::read_to_string(&path).with_context(|| format!("read {file}"))?;
        for (line, dependency) in
            dependencies(&source, package).with_context(|| format!("inspect {file}"))?
        {
            if let Some(rule) = rule_for(&module, &dependency) {
                actual
                    .entry(Edge {
                        file: file.clone(),
                        dependency,
                        rule: rule.to_owned(),
                    })
                    .or_insert(line);
            }
        }
    }

    let mut errors = Vec::new();
    for (edge, line) in &actual {
        if !allowed.contains(edge) {
            errors.push(format!(
                "{}:{line}: {}: {}",
                edge.file, edge.rule, edge.dependency
            ));
        }
    }
    for edge in &allowed {
        if !actual.contains_key(edge) {
            errors.push(format!(
                "Remove obsolete exception: {} -> {} ({})",
                edge.file, edge.dependency, edge.rule
            ));
        }
    }
    Ok(errors)
}
