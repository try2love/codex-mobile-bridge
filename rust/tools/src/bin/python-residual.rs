use anyhow::Context;
use std::collections::BTreeSet;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    if let Err(error) = run() {
        eprintln!("python-residual: {error}");
        std::process::exit(2);
    }
}

fn run() -> anyhow::Result<()> {
    let strict = env::args().skip(1).any(|arg| arg == "--strict");
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .ok_or_else(|| anyhow::anyhow!("cannot locate repository root"))?
        .to_path_buf();
    let listed = Command::new("git")
        .args([
            "ls-files",
            "-z",
            "--cached",
            "--others",
            "--exclude-standard",
        ])
        .current_dir(&root)
        .output()?;
    if !listed.status.success() {
        anyhow::bail!(
            "git ls-files failed: {}",
            String::from_utf8_lossy(&listed.stderr)
        );
    }

    let files = worktree_files(&root, &listed.stdout)?;
    let mut python_files = Vec::new();
    let mut call_sites = Vec::new();
    for path in files {
        let relative = display_relative(&path, &root);
        if is_python_file(&path) {
            python_files.push(relative.clone());
        }
        let source =
            fs::read_to_string(&path).with_context(|| format!("cannot read {relative}"))?;
        for (index, line) in source.lines().enumerate() {
            let trimmed = line.trim();
            if is_active_python_call(trimmed) {
                call_sites.push((relative.clone(), index + 1, trimmed.to_owned()));
            }
        }
    }

    println!(
        "Python files (tracked or non-ignored untracked): {}",
        python_files.len()
    );
    for path in &python_files {
        println!("  {path}");
    }
    println!(
        "Active Python call sites (historical notes excluded): {}",
        call_sites.len()
    );
    for (path, line, text) in &call_sites {
        println!("  {path}:{line}: {text}");
    }

    if strict && (!python_files.is_empty() || !call_sites.is_empty()) {
        eprintln!(
            "strict audit failed: {} Python file(s), {} active call site(s) remain",
            python_files.len(),
            call_sites.len()
        );
        std::process::exit(1);
    }
    Ok(())
}

fn worktree_files(root: &Path, listed: &[u8]) -> anyhow::Result<BTreeSet<PathBuf>> {
    let mut files = BTreeSet::new();
    for entry in listed
        .split(|byte| *byte == 0)
        .filter(|name| !name.is_empty())
    {
        let path = root.join(std::str::from_utf8(entry).context("non-UTF-8 Git path")?);
        if excluded_history(&path, root) || !is_scannable(&path) {
            continue;
        }
        // A tracked deletion remains in the index until it is staged.
        match path.symlink_metadata() {
            Ok(metadata) if metadata.is_file() => {
                files.insert(path);
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(error).with_context(|| format!("cannot inspect {}", path.display()));
            }
        }
    }
    Ok(files)
}

fn is_python_file(path: &Path) -> bool {
    matches!(
        path.extension()
            .and_then(|ext| ext.to_str())
            .map(str::to_ascii_lowercase)
            .as_deref(),
        Some("py" | "pyw" | "pyi")
    )
}

fn is_scannable(path: &Path) -> bool {
    matches!(
        path.extension()
            .and_then(|ext| ext.to_str())
            .map(str::to_ascii_lowercase)
            .as_deref(),
        Some(
            "py" | "pyw"
                | "pyi"
                | "rs"
                | "cjs"
                | "js"
                | "mjs"
                | "ts"
                | "tsx"
                | "json"
                | "yml"
                | "yaml"
                | "toml"
                | "ps1"
                | "sh"
                | "bash"
                | "command"
                | "bat"
                | "cmd"
                | "html"
                | "xml"
        )
    )
}

fn excluded_history(path: &Path, root: &Path) -> bool {
    path.starts_with(root.join(".agents").join("notes"))
}

fn display_relative(path: &Path, root: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

fn is_active_python_call(line: &str) -> bool {
    let lower = line.trim().to_ascii_lowercase();
    if lower.starts_with("#!") {
        return lower
            .split_whitespace()
            .any(|part| is_interpreter(part.rsplit('/').next().unwrap_or(part)));
    }
    if lower.starts_with('#') || lower.starts_with("//") || lower.starts_with("<!--") {
        return false;
    }
    let command = lower.trim_start_matches("- ");
    if command.starts_with("uses: actions/setup-python@") || command.starts_with("python-version:")
    {
        return true;
    }
    if command.starts_with("assert.")
        || command.starts_with("assert!(")
        || command.starts_with("self.assert")
        || command.starts_with("with patch")
        || command.starts_with('"') && !command.contains("\":") && !command.contains(".exe\" ")
    {
        return false;
    }
    if command.match_indices("sys.executable").any(|(index, _)| {
        let prefix = command[..index].trim_end();
        prefix.ends_with('[') || prefix.ends_with("createprocessw(")
    }) {
        return true;
    }
    command.match_indices("py").any(|(index, _)| {
        let before = &command[..index];
        if before.ends_with(|ch: char| ch.is_alphanumeric() || matches!(ch, '_' | '.' | '-')) {
            return false;
        }
        let tail = &command[index..];
        let end = tail
            .find(|ch: char| !ch.is_ascii_alphanumeric() && ch != '.')
            .unwrap_or(tail.len());
        let rest = &tail[end..];
        is_interpreter(&tail[..end])
            && (rest.is_empty()
                || rest.starts_with(char::is_whitespace)
                || rest.starts_with(['\'', '"']))
            && command_context(before, rest)
    })
}

fn is_interpreter(word: &str) -> bool {
    let name = word.strip_suffix(".exe").unwrap_or(word);
    matches!(
        name,
        "py" | "python" | "pythonw" | "python2" | "python3" | "python3w"
    ) || name
        .strip_prefix("python3.")
        .is_some_and(|minor| !minor.is_empty() && minor.bytes().all(|ch| ch.is_ascii_digit()))
}

fn command_context(before: &str, rest: &str) -> bool {
    if before.ends_with("\\\"") {
        return false;
    }
    let prefix = before.trim_end_matches(['\'', '"']).trim_end();
    let quoted = before.ends_with(['\'', '"']);
    if !quoted && (prefix.is_empty() || prefix.ends_with(['&', '|', ';'])) {
        return true;
    }
    if prefix.ends_with(['/', '\\'])
        && (prefix.starts_with('/') || prefix.starts_with('"') || prefix.starts_with("& "))
    {
        return true;
    }
    if matches!(
        prefix.rsplit([' ', '\t', '\'', '"']).next(),
        Some("exec" | "env" | "sudo" | "run:" | "shell:" | "call" | "command" | "start-process")
    ) || prefix.starts_with("run:") && prefix.contains('=')
        || prefix.starts_with('"') && prefix.ends_with("\":")
    {
        return true;
    }
    if quoted
        && [
            "command::new(",
            "process_start_info(",
            "spawn(",
            "spawnsync(",
            "exec(",
            "execsync(",
            "execfile(",
            "execfilesync(",
            "subprocess.",
            "popen(",
            "create_subprocess_exec(",
            "start([",
            "executable:",
            "--exec",
            "sys.executable or",
        ]
        .iter()
        .any(|marker| prefix.rsplit(';').next().unwrap_or(prefix).contains(marker))
    {
        return true;
    }
    // Embedded shell fragments can be arguments of a remote command.
    let args = rest.trim_start();
    quoted
        && !prefix.contains("==")
        && rest.starts_with(char::is_whitespace)
        && (args.starts_with('-')
            || args
                .split_whitespace()
                .next()
                .is_some_and(|arg| arg.trim_matches(['\'', '"']).ends_with(".py")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_existing_files_once_and_omits_historical_sources() -> anyhow::Result<()> {
        let root = tempfile::tempdir()?;
        let root = root.path();
        let notes = root.join(".agents").join("notes");
        fs::create_dir_all(&notes)?;
        fs::write(notes.join("history.py"), "")?;
        fs::write(root.join("kept.py"), "")?;
        let listed = b"kept.py\0deleted.py\0.agents/notes/history.py\0kept.py\0";
        assert_eq!(
            worktree_files(root, listed)?,
            BTreeSet::from([root.join("kept.py")])
        );
        Ok(())
    }

    #[test]
    fn detects_python_source_extensions_case_insensitively() {
        assert!(is_python_file(Path::new("bridge/entry.PY")));
        assert!(is_python_file(Path::new("types.pyi")));
        assert!(!is_python_file(Path::new("launcher.py.txt")));
    }

    #[test]
    fn scans_scripts_and_embedded_sources() {
        for path in [
            "scripts/job.py",
            "workflow.yml",
            "desktop/main.cjs",
            "src/main.rs",
        ] {
            assert!(is_scannable(Path::new(path)), "{path}");
        }
        assert!(!is_scannable(Path::new("README.md")));
    }

    #[test]
    fn excludes_only_historical_note_tree() {
        let root = Path::new("repo");
        assert!(excluded_history(
            Path::new("repo/.agents/notes/implemented/a.md"),
            root
        ));
        assert!(!excluded_history(
            Path::new("repo/tests/test_runner.py"),
            root
        ));
    }

    #[test]
    fn reports_active_calls_but_ignores_comment_mentions() {
        assert!(is_active_python_call(
            "spawn('python3', ['-B', 'script.py'])"
        ));
        assert!(is_active_python_call("run: python -m unittest discover"));
        assert!(!is_active_python_call("// python is mentioned in docs"));
        assert!(!is_active_python_call("# python is mentioned in docs"));
        assert!(!is_active_python_call("print('hello')"));
    }

    #[test]
    fn recognizes_process_and_workflow_contexts_without_matching_prose() {
        for example in [
            "cargo clippy --locked",
            "copy -r",
            "foo.py --help",
            "raise Error('Python Gateway 的连接已退役')",
            "name: test (matrix.python)",
            "somepython -m pip",
            "py:'python', js:'javascript'",
            "let allowed = /^(python(w|3)?|electron)/",
            "const match = item.run === 'python -m pip';",
            r#"const env={CMB_PYTHON:'D:/tools/python.exe'};"#,
            r#""  \"pack\": \"python3 scripts/package.py\"\n","#,
            "expect_err(\"missing helper must not fall back to Python or a local session\")",
        ] {
            assert!(!is_active_python_call(example), "{example}");
        }
        for example in [
            "   - uses: actions/setup-python@v5",
            "run: OPENSSL_STATIC=1 python -m pip",
            "execFileSync('python.exe', args)",
            "Command::new(\"python3.12\")",
            "cmd = ['--exec', 'python3']",
            "inner = 'exec python3 -u -c '",
            "{executable:process.env.CMB_PYTHON||(linux?'python3':'python')}",
            "py -3 script.py",
            r#""C:\Program Files\python.exe" -B script.py"#,
            "#!/usr/bin/env python3",
            "subprocess.run([sys.executable, '-B'])",
        ] {
            assert!(is_active_python_call(example), "{example}");
        }
    }
}
