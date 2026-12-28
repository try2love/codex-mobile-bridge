#[allow(dead_code)]
#[path = "../mobile_tests/mod.rs"]
mod mobile_tests;

use anyhow::{Context, Result, bail};
use mobile_tests::fixtures::{CONNECTION_ENTRY_HARNESS_PREFIX, CONNECTION_ENTRY_HARNESS_SUFFIX};
use mobile_tests::support::{
    JavaLookup, ensure_dir, method_with_braces, normalize_newlines, read_text, repo_root,
    resolve_java, run_java, run_javac, write_text,
};
use std::env;
use std::process::Command;
use std::time::Duration;

fn main() {
    if let Err(error) = run() {
        eprintln!("test-mobile-connection-entry: {error:#}");
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    let mut baseline = false;
    for argument in env::args().skip(1) {
        match argument.as_str() {
            "--baseline" => baseline = true,
            "--help" | "-h" => {
                println!(
                    "Compile native Android entry method against isolated platform storage/queue stubs."
                );
                return Ok(());
            }
            other => bail!("unrecognized argument: {other}"),
        }
    }
    let root = repo_root();
    let work = root.join(".tmp/mobile-connection-entry");
    ensure_dir(&work)?;
    let relative = "mobile/android/src/io/github/try2love/codexbridge/MainActivity.java";
    let source = if baseline {
        let output = Command::new("git")
            .args(["show", &format!("HEAD:{relative}")])
            .current_dir(&root)
            .output()
            .context("run git show for baseline source")?;
        if !output.status.success() {
            bail!(
                "git show HEAD:{relative} failed: {}",
                String::from_utf8_lossy(&output.stderr)
            );
        }
        let text = String::from_utf8(output.stdout).context("baseline MainActivity is UTF-8")?;
        normalize_newlines(&text)
    } else {
        read_text(&root.join(relative))?
    };
    let entry = method_with_braces(&source, " void loadWithRecovery(")?;
    let harness = format!(
        "{}{}{}",
        CONNECTION_ENTRY_HARNESS_PREFIX, entry, CONNECTION_ENTRY_HARNESS_SUFFIX
    );
    let entry_tests = work.join("EntryTests.java");
    write_text(&entry_tests, &harness)?;
    let javac = resolve_java(&root, "javac", JavaLookup::JavaHomeElsePath)?;
    let java = resolve_java(&root, "java", JavaLookup::JavaHomeElsePath)?;
    run_javac(
        &javac,
        &root,
        &work,
        false,
        None,
        std::slice::from_ref(&entry_tests),
    )?;
    let arguments = if baseline {
        vec!["baseline".to_owned()]
    } else {
        Vec::new()
    };
    run_java(
        &java,
        &root,
        std::slice::from_ref(&work),
        "EntryTests",
        &[],
        &arguments,
        Some(Duration::from_secs(15)),
    )?;
    Ok(())
}
