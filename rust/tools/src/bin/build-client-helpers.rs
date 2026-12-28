//! Compile the native desktop helpers and check each executable before packaging.
use anyhow::{Context, Result, bail, ensure};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};

fn run(cmd: &mut Command) -> Result<()> {
    ensure!(
        cmd.status()
            .with_context(|| format!("cannot run {:?}", cmd.get_program()))?
            .success(),
        "failed: {cmd:?}"
    );
    Ok(())
}
fn self_check(path: &Path, timeout: Option<Duration>) -> Result<()> {
    let mut cmd = Command::new(path);
    cmd.arg("--self-check");
    let Some(timeout) = timeout else {
        return run(&mut cmd);
    };
    let mut child = cmd.spawn()?;
    let start = Instant::now();
    loop {
        if let Some(status) = child.try_wait()? {
            ensure!(status.success(), "self-check failed: {}", path.display());
            return Ok(());
        }
        if start.elapsed() >= timeout {
            let _ = child.kill();
            child.wait()?;
            bail!("self-check timed out: {}", path.display())
        }
        std::thread::sleep(Duration::from_millis(25));
    }
}
fn build(
    root: &Path,
    target: &Path,
    os: &str,
    mut invoke: impl FnMut(&mut Command) -> Result<()>,
    mut check: impl FnMut(&Path, Option<Duration>) -> Result<()>,
) -> Result<()> {
    let source = root.join("bridge/platforms");
    fs::create_dir_all(target)?;
    if os == "macos" {
        let cache = root.join(".tmp/claude-helper/module-cache");
        fs::create_dir_all(&cache)?;
        for (src, name) in [
            ("claude-helper.swift", "claude-bridge-helper"),
            ("zcode-helper.swift", "zcode-bridge-helper"),
            ("codex-launcher.swift", "codex-launcher"),
            ("update-launcher.swift", "update-launcher"),
        ] {
            let out = target.join(name);
            invoke(
                Command::new("swiftc")
                    .args(["-O", "-module-cache-path"])
                    .arg(&cache)
                    .arg(source.join("macos").join(src))
                    .arg("-o")
                    .arg(&out),
            )?;
            invoke(Command::new("/usr/bin/strip").args(["-S", "-x"]).arg(&out))?;
            invoke(
                Command::new("/usr/bin/codesign")
                    .args(["--force", "--sign", "-"])
                    .arg(&out),
            )?;
            check(&out, Some(Duration::from_secs(10)))?;
        }
    } else if os == "windows" {
        let framework =
            PathBuf::from(std::env::var_os("WINDIR").unwrap_or_else(|| "C:/Windows".into()))
                .join("Microsoft.NET/Framework64/v4.0.30319");
        for (src, name) in [
            ("claude-helper.cs", "claude-bridge-helper.exe"),
            ("codex-quit-helper.cs", "codex-quit-helper.exe"),
            ("codex-launcher.cs", "codex-launcher.exe"),
        ] {
            let out = target.join(name);
            let mut cmd = Command::new(framework.join("csc.exe"));
            cmd.args([
                "/nologo",
                "/target:exe",
                "/platform:x64",
                "/optimize+",
                "/debug-",
            ])
            .arg(format!("/out:{}", out.display()));
            for dll in [
                "UIAutomationClient.dll",
                "UIAutomationTypes.dll",
                "WindowsBase.dll",
            ] {
                cmd.arg(format!(
                    "/reference:{}",
                    framework.join("WPF").join(dll).display()
                ));
            }
            invoke(
                cmd.arg("/reference:System.Web.Extensions.dll")
                    .arg(source.join("windows").join(src)),
            )?;
            check(&out, None)?;
        }
    }
    Ok(())
}
fn main() -> Result<()> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    build(
        &root,
        &root.join("dist/client-helpers"),
        std::env::consts::OS,
        run,
        self_check,
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    fn temp() -> Result<tempfile::TempDir> {
        let tmp = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.tmp");
        fs::create_dir_all(&tmp)?;
        Ok(tempfile::tempdir_in(tmp)?)
    }
    #[test]
    fn macos_signs_and_checks_every_helper() -> Result<()> {
        let tmp = temp()?;
        let mut commands = vec![];
        let mut checked = vec![];
        build(
            tmp.path(),
            &tmp.path().join("helpers"),
            "macos",
            |cmd| {
                commands.push(cmd.get_program().to_owned());
                Ok(())
            },
            |path, limit| {
                assert_eq!(limit, Some(Duration::from_secs(10)));
                checked.push(path.file_name().unwrap().to_owned());
                Ok(())
            },
        )?;
        assert_eq!(
            commands,
            ["swiftc", "/usr/bin/strip", "/usr/bin/codesign"].repeat(4)
        );
        assert_eq!(
            checked,
            [
                "claude-bridge-helper",
                "zcode-bridge-helper",
                "codex-launcher",
                "update-launcher"
            ]
        );
        Ok(())
    }
    #[test]
    fn failed_check_stops_build() -> Result<()> {
        let tmp = temp()?;
        let mut count = 0;
        let result = build(
            tmp.path(),
            &tmp.path().join("out"),
            "windows",
            |cmd| {
                assert!(cmd.get_args().any(|arg| arg == "/platform:x64"));
                count += 1;
                Ok(())
            },
            |_, _| bail!("failed"),
        );
        assert!(result.is_err());
        assert_eq!(count, 1);
        Ok(())
    }
    #[cfg(windows)]
    #[test]
    fn native_self_checks() -> Result<()> {
        let tmp = temp()?;
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        build(&root, tmp.path(), "windows", run, self_check)?;
        assert_eq!(fs::read_dir(tmp.path())?.count(), 3);
        Ok(())
    }
}
