use anyhow::{Context, bail};
use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;
use tempfile::tempdir;

fn main() {
    if let Err(error) = run() {
        eprintln!("test-native-binding-selection: {error:#}");
        std::process::exit(1);
    }
}

fn run() -> anyhow::Result<()> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .context("cannot locate repository root")?
        .to_path_buf();
    let source =
        root.join("mobile/android/src/io/github/try2love/codexbridge/BindingSelection.java");
    if !source.is_file() {
        bail!(
            "production binding selection source is missing: {}",
            source.display()
        );
    }

    let work = tempdir().context("create isolated Java test directory")?;
    let test_source = work.path().join("BindingSelectionTests.java");
    std::fs::write(
        &test_source,
        r#"package io.github.try2love.codexbridge;
final class BindingSelectionTests {
 static void eq(String expected,String actual){if(!expected.equals(actual))throw new AssertionError("expected "+expected+" got "+actual);}
 public static void main(String[] args){
  String own="codex_mobile_session_0123456789abcdef01234567";
  String other="codex_mobile_session_ffffffffffffffffffffffff";
  String header=other+"=other-token; "+own+"=own-token";
  eq(own+"=own-token",BindingSelection.match(header,header,own));
  eq("",BindingSelection.match(other+"=other-token",header,own));
  eq(own+"=own-token",BindingSelection.match("codex_mobile_session=own-token",header,own));
  eq("",BindingSelection.match("codex_mobile_session=old-token",header,own));
  eq("",BindingSelection.match(header,header,"codex_mobile_session_bad"));
  eq("codex_mobile_session=legacy-token",BindingSelection.match("codex_mobile_session=legacy-token", "codex_mobile_session=legacy-token", "codex_mobile_session"));
  System.out.println("Native binding cookie selection passed");
 }
}"#,
    )
    .context("write isolated Java assertions")?;

    let javac = java_tool("javac")?;
    let java = java_tool("java")?;
    let compile = Command::new(&javac)
        .arg("-d")
        .arg(work.path())
        .arg(&source)
        .arg(&test_source)
        .current_dir(&root)
        .output()
        .with_context(|| format!("start Java compiler {}", javac.display()))?;
    if !compile.status.success() {
        bail!(
            "Java compilation failed ({}):\n{}{}",
            compile.status,
            String::from_utf8_lossy(&compile.stdout),
            String::from_utf8_lossy(&compile.stderr)
        );
    }

    let output = Command::new(&java)
        .arg("-cp")
        .arg(work.path())
        .arg("io.github.try2love.codexbridge.BindingSelectionTests")
        .current_dir(&root)
        .output()
        .with_context(|| format!("start Java test runner {}", java.display()))?;
    print!("{}", String::from_utf8_lossy(&output.stdout));
    if !output.status.success() {
        bail!(
            "Java binding selection tests failed ({}):\n{}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        );
    }
    Ok(())
}

fn java_tool(name: &str) -> anyhow::Result<PathBuf> {
    if let Some(home) = env::var_os("JAVA_HOME") {
        let executable = if cfg!(windows) {
            format!("{name}.exe")
        } else {
            name.to_owned()
        };
        let path = PathBuf::from(home).join("bin").join(executable);
        if path.is_file() {
            return Ok(path);
        }
        bail!("JAVA_HOME is set but {} does not exist", path.display());
    }

    let path = env::var_os("PATH").context("JAVA_HOME and PATH are unavailable")?;
    for directory in env::split_paths(&path) {
        let candidate = directory.join(if cfg!(windows) {
            format!("{name}.exe")
        } else {
            name.to_owned()
        });
        if candidate.is_file() {
            return Ok(candidate);
        }
    }
    bail!("cannot find {name}; set JAVA_HOME or add it to PATH")
}
