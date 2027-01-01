//! Native UI Automation helpers use the same compiler and references in both builds.
use std::{
    path::{Path, PathBuf},
    process::Command,
};

pub fn compiler(source: &Path, output: &Path) -> Command {
    let framework =
        PathBuf::from(std::env::var_os("WINDIR").unwrap_or_else(|| "C:/Windows".into()))
            .join("Microsoft.NET/Framework64/v4.0.30319");
    let mut command = Command::new(framework.join("csc.exe"));
    command
        .args([
            "/nologo",
            "/target:exe",
            "/platform:x64",
            "/optimize+",
            "/debug-",
        ])
        .arg(format!(
            "/out:{}",
            output.to_string_lossy().replace('/', "\\")
        ));
    for dll in [
        "UIAutomationClient.dll",
        "UIAutomationTypes.dll",
        "WindowsBase.dll",
    ] {
        command.arg(format!(
            "/reference:{}",
            framework.join("WPF").join(dll).display()
        ));
    }
    // The .NET Framework compiler treats forward slashes as option separators.
    command
        .arg("/reference:System.Web.Extensions.dll")
        .arg(source.to_string_lossy().replace('/', "\\"));
    if matches!(
        source.file_name().and_then(|file| file.to_str()),
        Some("claude-helper.cs" | "codex-quit-helper.cs")
    ) {
        let identity = source.with_file_name("executable-identity.cs");
        command.arg(identity.to_string_lossy().replace('/', "\\"));
    }
    command
}
