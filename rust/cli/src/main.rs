#[cfg(target_os = "linux")]
mod cloud;
#[cfg(target_os = "linux")]
mod console;
#[cfg(target_os = "linux")]
mod control;
#[cfg(target_os = "linux")]
mod devices;
#[cfg(target_os = "linux")]
mod harness;
#[cfg(target_os = "linux")]
mod hook;
#[cfg(target_os = "linux")]
mod screen;
#[cfg(target_os = "linux")]
mod ssh;

#[cfg(target_os = "linux")]
fn main() -> anyhow::Result<()> {
    use anyhow::{Context, bail, ensure};
    use bridge_storage::Directory;
    use std::{env, io::IsTerminal, os::unix::fs::MetadataExt, path::PathBuf};

    let mut args = env::args_os().skip(1);
    if let Some(arg) = args.next() {
        if arg == "antigravity-hook" {
            return hook::run(args);
        }
        ensure!(args.next().is_none(), "请直接运行 bridge-cli");
        match arg.to_str() {
            Some("-V" | "--version") => println!("bridge-cli {}", env!("CARGO_PKG_VERSION")),
            Some("-h" | "--help") => println!(
                "bridge-cli\n打开终端控制台。D 管理登录设备与配对。C 管理云账号网页访问。H 管理 SSH 助手。A 管理 Antigravity Hook。W 在当前工作目录管理 Harness 官方 Web。Ctrl+C 离开，网关继续运行。按 S 再按 Y 停止网关。首次运行在界面中设置登录密码。"
            ),
            _ => bail!("请直接运行 bridge-cli"),
        }
        return Ok(());
    }
    let worker = env::var_os(control::WORKER).is_some();
    if worker {
        rustix::process::setsid()?;
    } else {
        ensure!(
            std::io::stdin().is_terminal() && std::io::stdout().is_terminal(),
            "请在交互终端中运行 bridge-cli"
        );
    }
    let home = PathBuf::from(env::var_os("HOME").context("缺少 HOME")?);
    let data = env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .unwrap_or_else(|| home.join(".local/share"));
    ensure!(data.is_absolute(), "资料目录必须使用绝对路径");
    let directory = Directory::open(data.join("bridge-cli-preview"))?;
    ensure!(
        directory.root().metadata()?.uid() == rustix::process::geteuid().as_raw(),
        "资料目录属于其他用户"
    );
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    if worker {
        runtime.block_on(control::run(directory))
    } else {
        let codex = env::var_os("CODEX_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".codex"));
        let config_root = env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .unwrap_or_else(|| home.join(".config"));
        let (legacy_data_dir, migration_error) = if directory.configured() {
            (None, None)
        } else {
            match bridge_storage::legacy_data_dir_from_config_root(&config_root) {
                Ok(path) => (path, None),
                Err(_) => (
                    None,
                    Some("旧资料位置无法安全核验，未导入；可以继续新建资料。".into()),
                ),
            }
        };
        runtime.block_on(console::run(
            directory,
            codex,
            config_root,
            legacy_data_dir,
            migration_error,
        ))
    }
}

#[cfg(not(target_os = "linux"))]
fn main() -> std::process::ExitCode {
    eprintln!("bridge-cli 适用于 Linux，请使用 bridge-desktop");
    std::process::ExitCode::FAILURE
}
