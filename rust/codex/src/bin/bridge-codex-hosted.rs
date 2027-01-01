#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
fn execute() -> anyhow::Result<i32> {
    use anyhow::{Context, ensure};
    use std::{collections::BTreeMap, path::PathBuf};
    let arguments = std::env::args_os().skip(1).collect::<Vec<_>>();
    let operation = arguments.first().and_then(|arg| arg.to_str());
    if operation == Some("--bridge-hosted-component-info") {
        ensure!(arguments.len() == 1, "组件版本查询不接受配置参数");
        println!(
            "{}",
            serde_json::json!({
                "version":env!("CARGO_PKG_VERSION"),
                "protocol":bridge_codex::hosted::windows::COMPONENT_PROTOCOL,
                "platform":"windows",
                "architecture":std::env::consts::ARCH
            })
        );
        return Ok(0);
    }
    if matches!(
        operation,
        Some(
            "--bridge-hosted-prepare"
                | "--bridge-hosted-prepare-ordinary"
                | "--bridge-hosted-register"
                | "--bridge-hosted-release"
                | "--bridge-hosted-status"
        )
    ) {
        let mut options = BTreeMap::new();
        let (pairs, remainder) = arguments[1..].as_chunks::<2>();
        for pair in pairs {
            ensure!(
                options
                    .insert(pair[0].clone(), PathBuf::from(&pair[1]))
                    .is_none(),
                "重复配置参数"
            );
        }
        let preparing = matches!(
            operation,
            Some("--bridge-hosted-prepare" | "--bridge-hosted-prepare-ordinary")
        );
        ensure!(
            remainder.is_empty() && options.len() == if preparing { 4 } else { 1 },
            "Hosted 参数数量无效"
        );
        let get = |key: &str| {
            options
                .get(std::ffi::OsStr::new(key))
                .context("缺少配置参数")
        };
        use bridge_codex::hosted::windows;
        match operation {
            Some("--bridge-hosted-prepare") => windows::prepare(
                get("--home")?,
                get("--application")?,
                get("--native")?,
                &std::env::current_exe()?,
                get("--consumer")?,
            )?,
            Some("--bridge-hosted-prepare-ordinary") => {
                let adapter = windows::prepare_ordinary(
                    get("--home")?,
                    get("--application")?,
                    get("--native")?,
                    &std::env::current_exe()?,
                    get("--consumer")?,
                )?;
                println!("{}", serde_json::json!({"adapter":adapter}));
            }
            Some("--bridge-hosted-register") => windows::register_ordinary(get("--home")?)?,
            Some("--bridge-hosted-release") => windows::release_ordinary(get("--home")?)?,
            Some("--bridge-hosted-status") => println!(
                "{}",
                serde_json::to_string(&windows::ordinary_status(get("--home")?)?)?
            ),
            _ => unreachable!(),
        }
        return Ok(0);
    }
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    // run() drains the private connections and reaps its only child. Do not
    // drop the runtime here: an outstanding Windows stdin blocking read can
    // otherwise wait forever before main reaches process::exit.
    let result = runtime.block_on(bridge_codex::hosted::windows::run_selected(arguments));
    runtime.shutdown_background();
    result
}
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn execute_unix() -> anyhow::Result<i32> {
    use anyhow::{Context, ensure};
    use bridge_codex::hosted::unix;
    use std::path::Path;
    let arguments = std::env::args_os().skip(1).collect::<Vec<_>>();
    let operation = arguments.first().and_then(|a| a.to_str());
    if operation == Some("--bridge-hosted-component-info") {
        ensure!(arguments.len() == 1, "组件版本查询不接受配置参数");
        println!(
            "{}",
            serde_json::json!({"version":env!("CARGO_PKG_VERSION"),
            "protocol":unix::COMPONENT_PROTOCOL,"platform":std::env::consts::OS,"architecture":std::env::consts::ARCH})
        );
        return Ok(0);
    }
    if operation == Some("--bridge-hosted-prepare") {
        let flags = ["--home", "--application", "--native", "--consumer"];
        ensure!(
            arguments.len() == 9
                && arguments[1..]
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .all(|p| flags.iter().any(|f| p[0] == *f))
                && flags.iter().all(|flag| arguments[1..]
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .filter(|p| p[0] == *flag)
                    .count()
                    == 1),
            "Hosted 准备参数无效"
        );
        let get = |flag: &str| {
            arguments[1..]
                .as_chunks::<2>()
                .0
                .iter()
                .find(|p| p[0] == flag)
                .map(|p| Path::new(&p[1]))
                .context("缺少准备参数")
        };
        let adapter = unix::prepare(
            get("--home")?,
            get("--application")?,
            get("--native")?,
            &std::env::current_exe()?.canonicalize()?,
            get("--consumer")?,
        )?;
        println!("{}", serde_json::json!({"adapter":adapter}));
        return Ok(0);
    }
    if operation == Some("--bridge-hosted-release") {
        ensure!(
            arguments.len() == 3 && arguments[1] == "--home",
            "Hosted 解除参数无效"
        );
        unix::set_enabled(Path::new(&arguments[2]), false)?;
        return Ok(0);
    }
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let result = runtime.block_on(unix::run_selected(arguments));
    runtime.shutdown_background();
    result
}
fn main() {
    #[cfg(windows)]
    let result = execute();
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    let result = execute_unix();
    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    let result: anyhow::Result<i32> = Err(anyhow::anyhow!(
        "Hosted Desktop 原生启动器当前只验收 Windows"
    ));
    match result {
        Ok(code) => std::process::exit(code),
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    }
}
