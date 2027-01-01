use anyhow::Result;
use ratatui::{
    Frame,
    crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers},
    layout::{Constraint, Layout},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Paragraph, Wrap},
};
use std::time::Duration;

use crate::control::Status;

const SETUP_FIELDS: usize = 5;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Setup {
    pub fields: [String; SETUP_FIELDS],
    pub field: usize,
    pub message: String,
    pub lan_hint: String,
}

impl Setup {
    pub fn new(home: std::path::PathBuf, lan_addresses: Vec<std::net::Ipv4Addr>) -> Self {
        Self {
            fields: [
                home.display().to_string(),
                "8787".into(),
                String::new(),
                String::new(),
                String::new(),
            ],
            field: 0,
            message: String::new(),
            lan_hint: if lan_addresses.is_empty() {
                "当前未发现可用私网地址".into()
            } else {
                format!(
                    "本机可用地址：{}",
                    lan_addresses
                        .iter()
                        .map(ToString::to_string)
                        .collect::<Vec<_>>()
                        .join("、")
                )
            },
        }
    }

    pub fn edit(&mut self, action: Action) -> bool {
        match action {
            Action::Previous => {
                self.field = self.field.saturating_sub(1);
                self.message.clear();
                true
            }
            Action::Next => {
                self.field = (self.field + 1).min(SETUP_FIELDS - 1);
                self.message.clear();
                true
            }
            Action::Submit if self.field + 1 < SETUP_FIELDS => {
                self.field += 1;
                self.message.clear();
                true
            }
            Action::Input(character) if !character.is_control() => {
                self.fields[self.field].push(character);
                self.message.clear();
                true
            }
            Action::Backspace => {
                self.fields[self.field].pop();
                self.message.clear();
                true
            }
            _ => false,
        }
    }
}

pub enum View {
    Cloud(Box<crate::cloud::Panel>),
    Harness(Box<crate::harness::Panel>),
    Hook {
        instance: uuid::Uuid,
        enable: bool,
    },
    Devices(Box<crate::devices::Panel>),
    Ssh(Box<crate::ssh::Panel>),
    Setup(Setup),
    LegacyMigration {
        source: std::path::PathBuf,
        config_root: std::path::PathBuf,
        default_home: std::path::PathBuf,
        lan_addresses: Vec<std::net::Ipv4Addr>,
        message: String,
    },
    Status {
        status: Option<Status>,
        message: String,
        confirm_stop: bool,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Action {
    Submit,
    Next,
    Previous,
    Input(char),
    Backspace,
    Escape,
    Stop,
    ConfirmStop,
    ConfirmMigration,
    SkipMigration,
    Refresh,
    Quit,
    Ignore,
}

fn setup_navigation(code: KeyCode, modifiers: KeyModifiers) -> Option<Action> {
    match code {
        KeyCode::Tab if modifiers.contains(KeyModifiers::SHIFT) => Some(Action::Previous),
        KeyCode::Tab | KeyCode::Down => Some(Action::Next),
        KeyCode::BackTab | KeyCode::Up => Some(Action::Previous),
        _ => None,
    }
}

pub async fn next_action(
    setup: bool,
    confirm_stop: bool,
    migration_prompt: bool,
) -> Result<Action> {
    loop {
        if event::poll(Duration::ZERO)? {
            let Event::Key(key) = event::read()? else {
                return Ok(Action::Ignore);
            };
            if key.kind != KeyEventKind::Press {
                continue;
            }
            if key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL) {
                return Ok(Action::Quit);
            }
            if migration_prompt {
                return Ok(migration_prompt_action(key.code));
            }
            if setup && let Some(action) = setup_navigation(key.code, key.modifiers) {
                return Ok(action);
            }
            return Ok(match key.code {
                KeyCode::Enter => Action::Submit,
                KeyCode::Esc => Action::Escape,
                KeyCode::Backspace => Action::Backspace,
                KeyCode::Char('q' | 'Q') if !setup => Action::Quit,
                KeyCode::Char('s' | 'S') if !setup => Action::Stop,
                KeyCode::Char('r' | 'R') if !setup => Action::Refresh,
                KeyCode::Char('y' | 'Y') if confirm_stop => Action::ConfirmStop,
                KeyCode::Char('n' | 'N') if !setup => Action::Escape,
                KeyCode::Char(character)
                    if key.modifiers.is_empty() || key.modifiers == KeyModifiers::SHIFT =>
                {
                    Action::Input(character)
                }
                _ => Action::Ignore,
            });
        }
        tokio::time::sleep(Duration::from_millis(40)).await;
    }
}

fn migration_prompt_action(code: KeyCode) -> Action {
    match code {
        KeyCode::Char('y' | 'Y') => Action::ConfirmMigration,
        KeyCode::Char('n' | 'N') | KeyCode::Esc => Action::SkipMigration,
        _ => Action::Ignore,
    }
}

pub(crate) fn field<'a>(name: &'a str, value: &'a str, selected: bool, secret: bool) -> Line<'a> {
    let style = if selected {
        Style::default()
            .fg(Color::Cyan)
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(Color::Gray)
    };
    let shown = if secret {
        "•".repeat(value.chars().count())
    } else {
        value.into()
    };
    let marker = if selected { "› " } else { "  " };
    Line::from(vec![
        Span::styled(marker, style),
        Span::styled(format!("{name}: "), style),
        Span::styled(shown, Style::default().fg(Color::White)),
    ])
}

pub fn render(frame: &mut Frame, view: &View) {
    let areas = Layout::vertical([
        Constraint::Length(3),
        Constraint::Min(5),
        Constraint::Length(4),
    ])
    .split(frame.area());
    let title = Paragraph::new("Codex Mobile Bridge  ·  Linux Console")
        .style(
            Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        )
        .block(Block::default().borders(Borders::ALL).title(" Bridge "));
    frame.render_widget(title, areas[0]);
    let (lines, message, help) = match view {
        View::Cloud(panel) => panel.render(),
        View::Harness(panel) => panel.render(),
        View::Hook { enable, .. } => (
            vec![
                Line::from(if *enable {
                    "启用 Antigravity Hook？"
                } else {
                    "停用 Antigravity Hook？"
                }),
                Line::from(
                    "仅修改当前用户 ~/.gemini/config/plugins/codex-mobile-bridge 中的插件。",
                ),
                Line::from(
                    "启用后，已继续的聊天可设置工具审批、排队和补充任务。默认由电脑端审批。",
                ),
                Line::from("更改后请在原客户端重新加载插件。"),
            ],
            "",
            "Y 确认    N / Esc 取消",
        ),
        View::Devices(panel) => panel.render(),
        View::Ssh(panel) => panel.render(areas[1]),
        View::Setup(form) => {
            let labels = [
                ("Codex 目录", false),
                ("HTTP 端口", false),
                ("局域网地址（逗号分隔，可留空）", false),
                ("登录密码", true),
                ("确认密码", true),
            ];
            let mut lines = vec![
                Line::from(Span::styled(
                    "首次启动 · 初始化私有资料",
                    Style::default()
                        .fg(Color::Yellow)
                        .add_modifier(Modifier::BOLD),
                )),
                Line::from("默认仅监听本机；填写局域网地址后才允许手机访问。"),
                Line::from(""),
            ];
            lines.extend(form.fields.iter().enumerate().map(|(index, value)| {
                field(labels[index].0, value, form.field == index, labels[index].1)
            }));
            lines.push(Line::from(Span::styled(
                form.lan_hint.as_str(),
                Style::default().fg(Color::DarkGray),
            )));
            (
                lines,
                form.message.as_str(),
                "↑/↓ 或 Tab/Shift+Tab 切换    Enter 下一项/保存    Esc 退出",
            )
        }
        View::LegacyMigration {
            source, message, ..
        } => (
            vec![
                Line::from(Span::styled(
                    "检测到旧版 Desktop 资料",
                    Style::default()
                        .fg(Color::Yellow)
                        .add_modifier(Modifier::BOLD),
                )),
                Line::from("旧资料来源："),
                Line::from(source.display().to_string()),
                Line::from(""),
                Line::from("确认后只导入受支持的 Codex 目录、端口、局域网、语言和登录验证摘要。"),
                Line::from("不会复制账号、凭据、绑定、会话历史、通知或 Gateway 运行状态。"),
                Line::from("旧目录原样保留；建议先退出旧版 Bridge，避免它并行修改设置。"),
            ],
            message.as_str(),
            "Y 导入白名单设置    N / Esc 跳过并新建    Ctrl+C 退出",
        ),
        View::Status {
            status,
            message,
            confirm_stop,
        } => {
            if *confirm_stop {
                (
                    vec![
                        Line::from(Span::styled(
                            "停止后台网关并断开手机访问？",
                            Style::default().fg(Color::Red).add_modifier(Modifier::BOLD),
                        )),
                        Line::from(""),
                        Line::from("按 Y 确认停止；按 N 或 Esc 取消。"),
                    ],
                    message.as_str(),
                    "停止只影响当前网关；Q 仍仅离开控制台",
                )
            } else if let Some(status) = status {
                let addresses = if status.urls.is_empty() {
                    "正在启动…".into()
                } else {
                    status.urls.join("    ")
                };
                (
                    vec![
                        Line::from(Span::styled(
                            "网关运行中",
                            Style::default()
                                .fg(Color::Green)
                                .add_modifier(Modifier::BOLD),
                        )),
                        Line::from(""),
                        Line::from(format!("进程 PID: {}", status.pid)),
                        Line::from(format!("实例: {}", status.instance_id)),
                        Line::from(format!("访问地址: {addresses}")),
                        Line::from(""),
                        Line::from("打开上面的地址，使用 admin 账户和设置的密码登录。"),
                    ],
                    message.as_str(),
                    "D 设备  C 云账号  H SSH  A Hook  W Harness  S 停止  R 重连  Q / Ctrl+C 仅离开控制台",
                )
            } else {
                (
                    vec![
                        Line::from(Span::styled(
                            "网关当前未连接",
                            Style::default()
                                .fg(Color::Yellow)
                                .add_modifier(Modifier::BOLD),
                        )),
                        Line::from(""),
                        Line::from("网关独立于终端运行，不会随 Ctrl+C 或关闭终端退出。"),
                        Line::from("再次运行 bridge-cli 可重新接管。"),
                    ],
                    message.as_str(),
                    "R 启动或重新连接    Q / Ctrl+C 离开控制台",
                )
            }
        }
    };
    let content = Paragraph::new(lines)
        .wrap(Wrap { trim: false })
        .block(Block::default().borders(Borders::ALL).title(" 状态与设置 "));
    frame.render_widget(content, areas[1]);
    let footer = Paragraph::new(vec![
        Line::from(message),
        Line::from(Span::styled(help, Style::default().fg(Color::DarkGray))),
    ])
    .centered()
    .block(Block::default().borders(Borders::ALL).title(" 快捷键 "));
    frame.render_widget(footer, areas[2]);
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::{Terminal, backend::TestBackend};
    use uuid::Uuid;

    fn text(terminal: &Terminal<TestBackend>) -> String {
        terminal.backend().to_string()
    }

    #[test]
    fn status_screen_shows_url_and_exit_semantics() -> Result<()> {
        let mut terminal = Terminal::new(TestBackend::new(100, 24))?;
        terminal.draw(|frame| {
            render(
                frame,
                &View::Status {
                    status: Some(Status {
                        instance_id: Uuid::nil(),
                        pid: 42,
                        urls: vec!["http://127.0.0.1:8787".into()],
                    }),
                    message: String::new(),
                    confirm_stop: false,
                },
            )
        })?;
        let output = text(&terminal);
        assert!(output.contains("网关运行中"));
        assert!(output.contains("http://127.0.0.1:8787"));
        assert!(output.contains("C 云账号"));
        assert!(output.contains("Ctrl+C 仅离开控制台"));
        Ok(())
    }

    #[test]
    fn stop_confirmation_and_secret_input_are_rendered_safely() -> Result<()> {
        let mut terminal = Terminal::new(TestBackend::new(90, 20))?;
        terminal.draw(|frame| {
            render(
                frame,
                &View::Status {
                    status: None,
                    message: String::new(),
                    confirm_stop: true,
                },
            )
        })?;
        assert!(text(&terminal).contains("按 Y 确认停止"));
        let mut terminal = Terminal::new(TestBackend::new(100, 20))?;
        terminal.draw(|frame| {
            render(
                frame,
                &View::Setup(Setup {
                    fields: [
                        "/home/test".into(),
                        "8787".into(),
                        "192.168.1.5".into(),
                        "secret-password".into(),
                        "secret-password".into(),
                    ],
                    field: 2,
                    message: String::new(),
                    lan_hint: "本机可用地址：192.168.1.5".into(),
                }),
            )
        })?;
        let output = text(&terminal);
        assert!(!output.contains("secret-password"));
        assert!(output.contains("••••••••••••••"));
        assert!(output.contains("局域网地址"));
        Ok(())
    }

    #[test]
    fn legacy_migration_prompt_explains_scope_and_requires_an_explicit_choice() -> Result<()> {
        let mut terminal = Terminal::new(TestBackend::new(112, 24))?;
        terminal.draw(|frame| {
            render(
                frame,
                &View::LegacyMigration {
                    source: "/fixture/old-gateway".into(),
                    config_root: "/fixture/config".into(),
                    default_home: "/fixture/codex".into(),
                    lan_addresses: Vec::new(),
                    message: String::new(),
                },
            )
        })?;
        let output = text(&terminal);
        assert!(output.contains("检测到旧版 Desktop 资料"));
        assert!(output.contains("/fixture/old-gateway"));
        assert!(output.contains("不会复制账号、凭据、绑定、会话历史、通知"));
        assert!(output.contains("Y 导入白名单设置"));
        assert!(output.contains("N / Esc 跳过并新建"));
        assert_eq!(
            migration_prompt_action(KeyCode::Char('Y')),
            Action::ConfirmMigration
        );
        assert_eq!(
            migration_prompt_action(KeyCode::Char('n')),
            Action::SkipMigration
        );
        assert_eq!(migration_prompt_action(KeyCode::Esc), Action::SkipMigration);
        assert_eq!(migration_prompt_action(KeyCode::Enter), Action::Ignore);
        Ok(())
    }

    #[test]
    fn setup_can_navigate_back_and_edit_before_saving() {
        let mut setup = Setup::new("/home/test".into(), vec!["192.168.1.5".parse().unwrap()]);
        assert!(setup.edit(Action::Submit));
        assert_eq!(setup.field, 1);
        assert!(setup.edit(Action::Next));
        assert_eq!(setup.field, 2);
        assert!(setup.edit(Action::Input('1')));
        assert_eq!(setup.fields[2], "1");
        assert!(setup.edit(Action::Previous));
        assert_eq!(setup.field, 1);
        assert!(setup.edit(Action::Previous));
        assert_eq!(setup.field, 0);
        assert!(setup.edit(Action::Input('x')));
        assert_eq!(setup.fields[0], "/home/testx");
    }

    #[test]
    fn terminal_tab_key_variants_navigate_in_both_directions() {
        assert_eq!(
            setup_navigation(KeyCode::Tab, KeyModifiers::NONE),
            Some(Action::Next)
        );
        assert_eq!(
            setup_navigation(KeyCode::Tab, KeyModifiers::SHIFT),
            Some(Action::Previous)
        );
        assert_eq!(
            setup_navigation(KeyCode::BackTab, KeyModifiers::NONE),
            Some(Action::Previous)
        );
        assert_eq!(
            setup_navigation(KeyCode::Up, KeyModifiers::NONE),
            Some(Action::Previous)
        );
    }
}
