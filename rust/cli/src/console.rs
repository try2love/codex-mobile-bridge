use anyhow::Result;
use bridge_storage::{Directory, Profile, migrate_legacy_profile};
use std::{net::Ipv4Addr, path::PathBuf, time::Duration};

use crate::{
    control,
    screen::{self, Action, Setup, View},
};

pub async fn run(
    directory: Directory,
    default_home: PathBuf,
    config_root: PathBuf,
    legacy_data_dir: Option<PathBuf>,
    migration_error: Option<String>,
) -> Result<()> {
    let mut terminal = ratatui::try_init()?;
    let lan_addresses = bridge_gateway::lan_interfaces()
        .unwrap_or_default()
        .into_iter()
        .map(|row| row.id)
        .collect::<Vec<_>>();
    let mut view = if directory.configured() {
        match control::start(&directory).await {
            Ok(status) => View::Status {
                status: Some(status),
                message: String::new(),
                confirm_stop: false,
            },
            Err(error) => View::Status {
                status: None,
                message: format!("无法启动网关：{error:#}。按 R 重试"),
                confirm_stop: false,
            },
        }
    } else if let Some(source) = legacy_data_dir {
        View::LegacyMigration {
            source,
            default_home,
            config_root,
            lan_addresses,
            message: String::new(),
        }
    } else {
        let mut form = Setup::new(default_home, lan_addresses);
        if let Some(message) = migration_error {
            form.message = message;
        }
        View::Setup(form)
    };
    let result = async {
        let mut update = tokio::time::interval(Duration::from_secs(2));
        let interrupt = tokio::signal::ctrl_c();
        tokio::pin!(interrupt);
        let mut hangup = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::hangup())?;
        loop {
            terminal.draw(|frame| screen::render(frame, &view))?;
            let text_input = matches!(view, View::Setup(_) | View::Devices(_) | View::Ssh(_) | View::Cloud(_));
            let confirm_stop = matches!(view, View::Status { confirm_stop: true, .. });
            let migration_prompt = matches!(view, View::LegacyMigration { .. });
            tokio::select! {
                signal = &mut interrupt => { signal?; break; },
                _ = hangup.recv() => break,
                _ = update.tick() => update_status(&directory, &mut view).await,
                action = screen::next_action(text_input, confirm_stop, migration_prompt) => if handle(action?, &directory, &mut view).await? { break; },
            }
        }
        Ok::<_, anyhow::Error>(())
    }.await;
    let restored = ratatui::try_restore();
    if let View::Devices(panel) = &mut view {
        panel.close_pair(&directory).await?;
    }
    restored?;
    result
}

async fn update_status(directory: &Directory, view: &mut View) {
    let active = match view {
        View::Cloud(panel) => Some(panel.instance),
        View::Harness(panel) => Some(panel.instance),
        View::Hook { instance, .. } => Some(*instance),
        View::Devices(panel) => Some(panel.status.instance_id),
        View::Ssh(panel) => Some(panel.instance),
        _ => None,
    };
    if let Some(instance) = active {
        match control::status(directory).await {
            Ok(Some(status)) if status.instance_id == instance => match view {
                View::Harness(panel) => panel.tick(directory).await,
                View::Devices(panel) => panel.tick(directory).await,
                View::Ssh(panel) => panel.tick(),
                View::Hook { .. } | View::Cloud(_) => {}
                _ => unreachable!(),
            },
            state => {
                *view = View::Status {
                    status: state.ok().flatten(),
                    message: "已离开管理页，请重新核对网关实例".into(),
                    confirm_stop: false,
                }
            }
        }
        return;
    }
    let View::Status {
        status,
        message,
        confirm_stop,
    } = view
    else {
        return;
    };
    if *confirm_stop {
        return;
    }
    match control::status(directory).await {
        Ok(current) => {
            if current.as_ref().map(|item| item.instance_id)
                != status.as_ref().map(|item| item.instance_id)
            {
                *status = current;
                *message = if status.is_some() {
                    "已连接到新实例"
                } else {
                    "网关已断开，按 R 重新连接"
                }
                .into();
            }
        }
        Err(error) => {
            *status = None;
            *message = format!("无法确认网关状态：{error:#}");
            *confirm_stop = false;
        }
    }
}

fn initialize(directory: &Directory, form: &Setup) -> std::result::Result<(), (usize, String)> {
    let [home, port, lan, password, confirm] = &form.fields;
    let home = PathBuf::from(home);
    if !home.is_absolute() || !home.is_dir() {
        return Err((0, "请填写已有 Codex 目录的绝对路径".into()));
    }
    let port = port
        .parse::<u16>()
        .map_err(|error| (1, format!("端口范围为 0 到 65535：{error}")))?;
    let available = bridge_gateway::lan_interfaces()
        .map_err(|error| (2, format!("无法枚举本机网络地址：{error}")))?;
    let mut interfaces = Vec::new();
    for address in lan
        .split(',')
        .map(str::trim)
        .filter(|item| !item.is_empty())
    {
        let address = address
            .parse::<Ipv4Addr>()
            .map_err(|error| (2, format!("请填写本机私网 IPv4 地址：{error}")))?;
        if !address.is_private() || !available.iter().any(|row| row.id == address) {
            return Err((2, format!("{address} 不是当前可用的本机私网地址")));
        }
        if !interfaces.contains(&address) {
            interfaces.push(address);
        }
    }
    if password != confirm {
        return Err((4, "两次输入的密码不一致".into()));
    }
    let mut profile =
        Profile::new(home, port, password).map_err(|error| (3, format!("{error:#}")))?;
    if !interfaces.is_empty() {
        profile.lan = true;
        profile.lan_interfaces = Some(interfaces);
    }
    directory
        .initialize(&profile)
        .map_err(|error| (form.field, format!("{error:#}")))
}

async fn handle(action: Action, directory: &Directory, view: &mut View) -> Result<bool> {
    if action == Action::Quit {
        return Ok(true);
    }
    if let View::Hook { instance, enable } = *view {
        let message = match action {
            Action::Input('y' | 'Y') => {
                let operation = control::access::Operation::HookEnabled(enable);
                match control::access::send(directory, instance, operation).await {
                    Ok(_) if enable => "已启用 Antigravity Hook，请在原客户端重新加载插件".into(),
                    Ok(_) => "已停用 Antigravity Hook".into(),
                    Err(error) => format!("未确认 Hook 状态。{error}"),
                }
            }
            Action::Escape => String::new(),
            _ => return Ok(false),
        };
        *view = View::Status {
            status: control::status(directory).await.ok().flatten(),
            message,
            confirm_stop: false,
        };
        return Ok(false);
    }
    if matches!(
        view,
        View::Devices(_) | View::Ssh(_) | View::Harness(_) | View::Cloud(_)
    ) {
        let editing = matches!(view, View::Devices(panel) if panel.editing())
            || matches!(view, View::Cloud(panel) if panel.editing());
        if !editing && matches!(action, Action::Input('q' | 'Q')) {
            return Ok(true);
        }
        let leave = match view {
            View::Cloud(panel) => panel.handle(action, directory).await,
            View::Harness(panel) => panel.handle(action, directory).await,
            View::Devices(panel) => panel.handle(action, directory).await,
            View::Ssh(panel) => panel.handle(action, directory),
            _ => unreachable!(),
        };
        if leave {
            *view = View::Status {
                status: control::status(directory).await.ok().flatten(),
                message: String::new(),
                confirm_stop: false,
            };
        }
        return Ok(false);
    }
    if let View::LegacyMigration {
        source,
        default_home,
        config_root,
        lan_addresses,
        ..
    } = view
    {
        if matches!(action, Action::SkipMigration | Action::Escape) {
            *view = View::Setup(Setup::new(default_home.clone(), lan_addresses.clone()));
            return Ok(false);
        }
        if action != Action::ConfirmMigration {
            return Ok(false);
        }
        let source = source.clone();
        let default_home = default_home.clone();
        let config_root = config_root.clone();
        let lan_addresses = lan_addresses.clone();
        let current_source = bridge_storage::legacy_data_dir_from_config_root(&config_root);
        if !matches!(current_source, Ok(Some(ref current)) if current == &source) {
            let mut form = Setup::new(default_home, lan_addresses);
            form.message = "旧资料位置已变化或无法核验；原资料保留，可继续新建 Rust 资料。".into();
            *view = View::Setup(form);
            return Ok(false);
        }
        match migrate_legacy_profile(directory, &source) {
            Ok(true) => {
                *view = match control::start(directory).await {
                    Ok(status) => View::Status {
                        status: Some(status),
                        message: "已导入受支持的旧资料并启动 Rust Gateway".into(),
                        confirm_stop: false,
                    },
                    Err(error) => View::Status {
                        status: None,
                        message: format!("资料已导入，Gateway 启动失败。{error:#}"),
                        confirm_stop: false,
                    },
                };
            }
            Ok(false) => {
                let mut form = Setup::new(default_home, lan_addresses);
                form.message =
                    "旧版本配置不受支持或不完整；原资料保留，可继续新建 Rust 资料。".into();
                *view = View::Setup(form);
            }
            Err(_) => {
                if directory.configured() {
                    *view = View::Status {
                        status: None,
                        message: "旧资料导入未完整确认；资料已保留，请重新启动检查迁移回执。"
                            .into(),
                        confirm_stop: false,
                    };
                } else {
                    let mut form = Setup::new(default_home, lan_addresses);
                    form.message =
                        "旧资料无法安全导入，原资料未改写；可以继续新建 Rust 资料。".into();
                    *view = View::Setup(form);
                }
            }
        }
        return Ok(false);
    }
    if let View::Setup(form) = view {
        if action == Action::Escape {
            return Ok(true);
        }
        if form.edit(action) {
            return Ok(false);
        }
        if action != Action::Submit {
            return Ok(false);
        }
        if let Err((field, error)) = initialize(directory, form) {
            form.field = field;
            form.message = error;
            return Ok(false);
        }
        *view = match control::start(directory).await {
            Ok(status) => View::Status {
                status: Some(status),
                message: "网关已启动".into(),
                confirm_stop: false,
            },
            Err(error) => View::Status {
                status: None,
                message: format!("资料已保存，启动失败。{error:#}"),
                confirm_stop: false,
            },
        };
        return Ok(false);
    }
    let View::Status {
        status,
        message,
        confirm_stop,
    } = view
    else {
        unreachable!()
    };
    match action {
        Action::Escape => *confirm_stop = false,
        Action::Input('c' | 'C') if !*confirm_stop => {
            if let Some(current) = status {
                match crate::cloud::Panel::open(directory, current.instance_id).await {
                    Ok(panel) => *view = View::Cloud(Box::new(panel)),
                    Err(error) => *message = format!("云账号不可用。{error}"),
                }
            }
        }
        Action::Input('w' | 'W') if !*confirm_stop => {
            if let Some(current) = status {
                match crate::harness::Panel::open(directory, current.instance_id).await {
                    Ok(panel) => *view = View::Harness(Box::new(panel)),
                    Err(error) => *message = format!("无法核验 Harness。{error}"),
                }
            }
        }
        Action::Input('a' | 'A') if !*confirm_stop => {
            if let Some(current) = status {
                let instance = current.instance_id;
                match control::access::send(
                    directory,
                    instance,
                    control::access::Operation::HookStatus,
                )
                .await
                {
                    Ok(result) if result["enabled"].is_boolean() => {
                        *view = View::Hook {
                            instance,
                            enable: result["enabled"] == false,
                        };
                    }
                    _ => *message = "无法核验 Antigravity 插件，已有其他安装或目录权限不符".into(),
                }
            }
        }
        Action::Input('h' | 'H') if !*confirm_stop => {
            if let Some(current) = status {
                match crate::ssh::Panel::open(directory, current.instance_id).await {
                    Ok(panel) => *view = View::Ssh(Box::new(panel)),
                    Err(error) => *message = format!("SSH 助手不可用。{error}"),
                }
            }
        }
        Action::Input('d' | 'D') if !*confirm_stop => {
            let Some(current) = status else {
                return Ok(false);
            };
            match crate::devices::Panel::open(directory, current).await {
                Ok(panel) => *view = View::Devices(Box::new(panel)),
                Err(error) => *message = format!("设备管理不可用。{error}"),
            }
        }
        Action::Stop if status.is_some() => *confirm_stop = true,
        Action::ConfirmStop if *confirm_stop => {
            *confirm_stop = false;
            if let Some(current) = status {
                match control::stop(directory, current.instance_id).await {
                    Ok(()) => {
                        *status = None;
                        *message = "网关已停止，按 R 可重新启动".into();
                    }
                    Err(error) => *message = format!("未确认停止。{error:#}"),
                }
            }
        }
        Action::Refresh if !*confirm_stop => match control::start(directory).await {
            Ok(current) => {
                *status = Some(current);
                *message = "已连接到网关".into();
            }
            Err(error) => *message = format!("无法启动网关。{error:#}"),
        },
        _ => {}
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn skipping_legacy_import_enters_setup_without_reading_or_writing_the_source()
    -> Result<()> {
        let root = tempfile::tempdir()?;
        let source = root.path().join("old-gateway");
        std::fs::create_dir(&source)?;
        std::fs::write(source.join("config.json"), b"old-config")?;
        std::fs::write(source.join("desktop.json"), b"old-desktop")?;
        let config_before = std::fs::read(source.join("config.json"))?;
        let desktop_before = std::fs::read(source.join("desktop.json"))?;
        let directory = Directory::open(root.path().join("new-rust-profile"))?;
        let mut view = View::LegacyMigration {
            source: source.clone(),
            config_root: root.path().join("config"),
            default_home: root.path().join("codex"),
            lan_addresses: Vec::new(),
            message: String::new(),
        };

        assert!(!handle(Action::SkipMigration, &directory, &mut view).await?);
        assert!(matches!(view, View::Setup(_)));
        assert!(!directory.configured());
        assert_eq!(std::fs::read(source.join("config.json"))?, config_before);
        assert_eq!(std::fs::read(source.join("desktop.json"))?, desktop_before);
        Ok(())
    }

    #[tokio::test]
    async fn changed_legacy_pointer_after_prompt_rejects_import_without_touching_either_source()
    -> Result<()> {
        let root = tempfile::tempdir()?;
        let config_root = root.path().join("config");
        let location_dir = config_root.join("codex-mobile-bridge-desktop");
        std::fs::create_dir_all(&location_dir)?;
        let location = location_dir.join("bridge-location.json");
        let source_a = root.path().join("old-a");
        let source_b = root.path().join("old-b");
        for (source, config, desktop) in [
            (
                &source_a,
                b"old-a-config".as_slice(),
                b"old-a-desktop".as_slice(),
            ),
            (
                &source_b,
                b"old-b-config".as_slice(),
                b"old-b-desktop".as_slice(),
            ),
        ] {
            std::fs::create_dir(source)?;
            std::fs::write(source.join("config.json"), config)?;
            std::fs::write(source.join("desktop.json"), desktop)?;
        }
        std::fs::write(
            &location,
            serde_json::to_vec(&serde_json::json!({"dataDir":source_a}))?,
        )?;
        let source_a_before = std::fs::read(source_a.join("config.json"))?;
        let source_a_desktop_before = std::fs::read(source_a.join("desktop.json"))?;
        let source_b_before = std::fs::read(source_b.join("config.json"))?;
        let source_b_desktop_before = std::fs::read(source_b.join("desktop.json"))?;
        let directory = Directory::open(root.path().join("new-rust-profile"))?;
        let mut view = View::LegacyMigration {
            source: source_a.clone(),
            config_root: config_root.clone(),
            default_home: root.path().join("codex"),
            lan_addresses: Vec::new(),
            message: String::new(),
        };
        std::fs::write(
            &location,
            serde_json::to_vec(&serde_json::json!({"dataDir":source_b}))?,
        )?;

        assert!(!handle(Action::ConfirmMigration, &directory, &mut view).await?);
        assert!(matches!(view, View::Setup(_)));
        assert!(!directory.configured());
        assert_eq!(
            std::fs::read(source_a.join("config.json"))?,
            source_a_before
        );
        assert_eq!(
            std::fs::read(source_a.join("desktop.json"))?,
            source_a_desktop_before
        );
        assert_eq!(
            std::fs::read(source_b.join("config.json"))?,
            source_b_before
        );
        assert_eq!(
            std::fs::read(source_b.join("desktop.json"))?,
            source_b_desktop_before
        );
        Ok(())
    }

    #[test]
    fn setup_validation_returns_to_the_bad_field_and_allows_correction() -> Result<()> {
        let root = tempfile::tempdir()?;
        let codex = root.path().join("codex");
        std::fs::create_dir(&codex)?;
        let directory = Directory::open(root.path().join("data"))?;
        let mut form = Setup::new(codex.clone(), Vec::new());
        form.fields[1] = "not-a-port".into();
        form.fields[3] = "a-valid-password".into();
        form.fields[4] = "a-valid-password".into();
        assert_eq!(initialize(&directory, &form).unwrap_err().0, 1);
        assert!(!directory.configured());

        form.fields[1] = "0".into();
        form.fields[2] = "not-an-ip".into();
        assert_eq!(initialize(&directory, &form).unwrap_err().0, 2);
        assert!(!directory.configured());

        form.fields[2].clear();
        initialize(&directory, &form).map_err(|(_, error)| anyhow::anyhow!(error))?;
        let profile = directory.read()?;
        assert_eq!(profile.port, 0);
        assert_eq!(profile.codex_home, codex);
        Ok(())
    }
}
