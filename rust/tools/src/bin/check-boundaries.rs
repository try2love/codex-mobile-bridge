//! Check Python module import direction without importing or starting the application.
mod check_boundaries;

use anyhow::Result;
use check_boundaries::{
    parser::dependencies,
    rules::{check, read_exceptions},
};
use std::{
    env,
    path::{Path, PathBuf},
    process::ExitCode,
};

fn locate_root() -> Result<Option<PathBuf>> {
    let mut args = env::args_os().skip(1);
    let usage = "Usage: check-boundaries [--root PATH]";
    match args.next() {
        None => Ok(Some(Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."))),
        Some(flag) if flag == "--help" || flag == "-h" => {
            println!("{usage}");
            Ok(None)
        }
        Some(flag) if flag == "--root" => {
            let root = PathBuf::from(args.next().ok_or_else(|| anyhow::anyhow!(usage))?);
            anyhow::ensure!(
                args.next().is_none() && !root.as_os_str().is_empty(),
                "{usage}"
            );
            Ok(Some(root))
        }
        Some(other) => {
            let root = other
                .to_str()
                .and_then(|s| s.strip_prefix("--root="))
                .filter(|s| !s.is_empty())
                .map(PathBuf::from)
                .ok_or_else(|| anyhow::anyhow!(usage))?;
            anyhow::ensure!(args.next().is_none(), "{usage}");
            Ok(Some(root))
        }
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(code) => code,
        Err(error) => {
            eprintln!("check-boundaries: {error:#}");
            ExitCode::from(2)
        }
    }
}

fn run() -> Result<ExitCode> {
    let Some(root) = locate_root()? else {
        return Ok(ExitCode::SUCCESS);
    };
    let exceptions = read_exceptions(&root)?;
    let errors = check(&root, &exceptions, dependencies)?;
    if !errors.is_empty() {
        eprintln!("{}", errors.join("\n"));
        return Ok(ExitCode::from(1));
    }
    println!(
        "Module boundaries passed; {} explicit legacy edges remain.",
        exceptions.len()
    );
    Ok(ExitCode::SUCCESS)
}
