use crate::{
    control::{
        Status,
        access::{self, Operation},
    },
    screen::Action,
};
use anyhow::{Context, Result, ensure};
use bridge_gateway::{AuthDevicesCommand as Devices, IpAccessPolicy, PairingProof};
use bridge_storage::Directory;
use ratatui::{style::Color, text::Line};
use serde::Deserialize;
use std::net::{IpAddr, SocketAddrV4};
use uuid::Uuid;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Login {
    id: String,
    ip: IpAddr,
    name: String,
    last_seen: u64,
    client_info: ClientInfo,
    #[serde(default)]
    confirmation_pending: bool,
}

#[derive(Deserialize)]
struct ClientInfo {
    platform: Option<String>,
    browser: Option<String>,
    model: Option<String>,
}

#[derive(Deserialize)]
struct Block {
    ip: IpAddr,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Snapshot {
    sessions: Vec<Login>,
    auto_blocks: Vec<Block>,
    policy: IpAccessPolicy,
}

impl Snapshot {
    fn blocked(&self) -> Vec<IpAddr> {
        let mut blocked = self.policy.blocklist.clone();
        blocked.extend(self.auto_blocks.iter().map(|block| block.ip));
        blocked.sort_unstable();
        blocked.dedup();
        blocked
    }
}

enum Edit {
    Rename(String),
    Approve(String),
    Allow,
    Block,
}

enum Page {
    Devices,
    Edit(Edit, String),
    Confirm(String, Box<Operation>),
    Origins,
    Pair { id: Uuid, link: String },
}

pub(crate) struct Panel {
    pub status: Status,
    snapshot: Snapshot,
    origins: Vec<String>,
    index: usize,
    page: Page,
    message: String,
}

fn readable(value: &str) -> String {
    value.chars().filter(|c| !c.is_control()).take(80).collect()
}

fn addresses(ips: &[IpAddr]) -> String {
    ips.iter()
        .map(IpAddr::to_string)
        .collect::<Vec<_>>()
        .join(",")
}

impl Panel {
    pub async fn open(directory: &Directory, status: &Status) -> Result<Self> {
        let value = access::send(
            directory,
            status.instance_id,
            Operation::Devices(Devices::List),
        )
        .await?;
        let origins = status
            .urls
            .iter()
            .filter(|url| {
                url.strip_prefix("https://").is_some_and(|host| {
                    host.parse::<SocketAddrV4>()
                        .is_ok_and(|addr| addr.ip().is_private())
                        || host
                            .parse::<std::net::Ipv4Addr>()
                            .is_ok_and(|addr| addr.is_private())
                })
            })
            .cloned()
            .collect();
        Ok(Self {
            status: status.clone(),
            snapshot: serde_json::from_value(value)?,
            origins,
            index: 0,
            page: Page::Devices,
            message: String::new(),
        })
    }

    pub fn editing(&self) -> bool {
        matches!(self.page, Page::Edit(..))
    }

    fn len(&self) -> usize {
        if matches!(self.page, Page::Origins) {
            return self.origins.len();
        }
        self.snapshot.sessions.len() + self.snapshot.blocked().len()
    }

    fn reset(&mut self, message: &str) {
        self.page = Page::Devices;
        self.index = 0;
        self.message = message.into();
    }

    pub async fn tick(&mut self, directory: &Directory) {
        if let Page::Pair { id, .. } = self.page {
            match access::send(
                directory,
                self.status.instance_id,
                Operation::PairStatus(id),
            )
            .await
            {
                Ok(value) => match value["states"][id.to_string()].as_str() {
                    Some("active") => self.message.clear(),
                    Some("used") => self.reset("配对链接已使用，按 R 刷新设备"),
                    _ => self.reset("配对链接已失效"),
                },
                Err(_) => self.message = "配对状态未确认，请重新检查网关".into(),
            }
        }
    }

    pub async fn close_pair(&mut self, directory: &Directory) -> Result<()> {
        if let Page::Pair { id, .. } = self.page {
            let reply = access::send(
                directory,
                self.status.instance_id,
                Operation::CancelPair(id),
            )
            .await?;
            self.reset(match reply["state"].as_str() {
                Some("used") => "配对链接已使用，按 R 刷新设备",
                Some("revoked") => "配对链接已撤销",
                _ => "配对链接已失效",
            });
        }
        Ok(())
    }

    pub async fn handle(&mut self, action: Action, directory: &Directory) -> bool {
        self.message.clear();
        match self.apply(action, directory).await {
            Ok(back) => back,
            Err(error) => {
                self.message = readable(&error.to_string());
                false
            }
        }
    }

    async fn apply(&mut self, action: Action, directory: &Directory) -> Result<bool> {
        if action == Action::Escape {
            if matches!(self.page, Page::Devices) {
                return Ok(true);
            }
            if matches!(self.page, Page::Pair { .. }) {
                self.close_pair(directory).await?;
            } else {
                self.reset("已取消");
            }
            return Ok(false);
        }
        let instance = self.status.instance_id;
        if let Page::Edit(kind, text) = &mut self.page {
            match action {
                Action::Input(c) if matches!(kind, Edit::Approve(_)) => {
                    if c.is_ascii_digit() && text.len() < 6 {
                        text.push(c);
                    }
                }
                Action::Input(c) if !c.is_control() && text.len() < 12000 => text.push(c),
                Action::Backspace => {
                    text.pop();
                }
                Action::Submit => {
                    let (message, operation) = match kind {
                        Edit::Approve(id) => {
                            ensure!(text.len() == 6, "请输入手机上显示的六位确认码");
                            (
                                "确认允许所选手机继续访问网关？".to_owned(),
                                Operation::Devices(Devices::ApproveDevice {
                                    id: id.clone(),
                                    code: text.clone(),
                                }),
                            )
                        }
                        Edit::Rename(id) => {
                            let name = bridge_storage::device_info::validate_device_name(text)?;
                            (
                                format!("确认修改设备名称为“{name}”？"),
                                Operation::Devices(Devices::Rename {
                                    id: id.clone(),
                                    name,
                                }),
                            )
                        }
                        Edit::Allow | Edit::Block => {
                            let ips = text
                                .split(',')
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                                .map(str::parse)
                                .collect::<Result<Vec<IpAddr>, _>>()
                                .context("请填写逗号分隔的 IP 地址")?;
                            let expected = self.snapshot.policy.clone();
                            let mut next = expected.clone();
                            let label = if matches!(kind, Edit::Allow) {
                                next.allowlist_enabled = !ips.is_empty();
                                next.allowlist = ips;
                                if next.allowlist_enabled {
                                    "允许名单"
                                } else {
                                    "关闭允许名单"
                                }
                            } else {
                                next.blocklist = ips;
                                "手动封禁名单"
                            };
                            let next = next.normalize()?;
                            (
                                format!("确认保存{label}？不符合规则的登录将立即失效。"),
                                Operation::Policy { expected, next },
                            )
                        }
                    };
                    self.page = Page::Confirm(message, Box::new(operation));
                }
                _ => {}
            }
            return Ok(false);
        }
        if matches!(self.page, Page::Confirm(..)) {
            match action {
                Action::Input('n' | 'N') => self.reset("已取消"),
                Action::Input('y' | 'Y') => {
                    let Page::Confirm(_, op) = std::mem::replace(&mut self.page, Page::Devices)
                    else {
                        unreachable!()
                    };
                    let reply = access::send(directory, instance, *op).await?;
                    self.snapshot = serde_json::from_value(reply)?;
                    self.reset("设备状态已更新");
                }
                _ => {}
            }
            return Ok(false);
        }
        if matches!(self.page, Page::Pair { .. }) {
            return Ok(false);
        }
        match action {
            Action::Previous => self.index = self.index.saturating_sub(1),
            Action::Next => self.index = (self.index + 1).min(self.len().saturating_sub(1)),
            Action::Submit if matches!(self.page, Page::Origins) => {
                let origin = self.origins.get(self.index).context("局域网入口已失效")?;
                let (proof, link) = PairingProof::prepare(origin);
                let result = access::send(directory, instance, Operation::Pair(proof)).await?;
                self.page = Page::Pair {
                    id: serde_json::from_value(result["id"].clone())?,
                    link,
                };
            }
            Action::Input(key) if matches!(self.page, Page::Devices) => {
                self.command(key.to_ascii_lowercase(), directory).await?
            }
            _ => {}
        }
        Ok(false)
    }

    async fn command(&mut self, key: char, directory: &Directory) -> Result<()> {
        match key {
            'r' => *self = Self::open(directory, &self.status).await?,
            'p' => {
                ensure!(!self.origins.is_empty(), "请先配置局域网入口");
                self.index = 0;
                self.page = Page::Origins;
            }
            'a' => self.page = Page::Edit(Edit::Allow, addresses(&self.snapshot.policy.allowlist)),
            'f' => self.page = Page::Edit(Edit::Block, addresses(&self.snapshot.policy.blocklist)),
            'u' | 'n' | 'x' | 'b' | 'c' => {
                if let Some(login) = self.snapshot.sessions.get(self.index) {
                    let id = login.id.clone();
                    let ip = login.ip;
                    self.page = match key {
                        'c' => {
                            ensure!(
                                login.confirmation_pending,
                                "所选设备没有待确认的请求，请按 R 刷新"
                            );
                            Page::Edit(Edit::Approve(id), String::new())
                        }
                        'u' => {
                            let v = access::send(
                                directory,
                                self.status.instance_id,
                                Operation::Devices(Devices::Usage { id }),
                            )
                            .await?;
                            self.message =
                                format!("传输 {} 字节，缓存复用 {} 字节", v["bytes"], v["reused"]);
                            Page::Devices
                        }
                        'n' => Page::Edit(Edit::Rename(id), login.name.clone()),
                        'x' => Page::Confirm(
                            format!("确认撤销当前所选设备的登录（{ip}）？"),
                            Box::new(Operation::Devices(Devices::Revoke { id })),
                        ),
                        _ => Page::Confirm(
                            format!("确认封禁 {ip} 并断开此地址的全部登录？"),
                            Box::new(Operation::Devices(Devices::Block { id })),
                        ),
                    };
                } else if key == 'b'
                    && let Some(&ip) = self
                        .snapshot
                        .blocked()
                        .get(self.index - self.snapshot.sessions.len())
                {
                    self.page = Page::Confirm(
                        format!("确认解除 {ip} 的封禁？"),
                        Box::new(Operation::Devices(Devices::Unblock { ip })),
                    );
                }
            }
            _ => {}
        }
        Ok(())
    }

    pub fn render(&self) -> (Vec<Line<'_>>, &str, &str) {
        let mut lines = vec![Line::from("登录设备与手机配对"), Line::from("")];
        let help = match &self.page {
            Page::Devices => {
                lines.push(Line::from(format!(
                    "登录设备 {}    已封禁 {}    允许名单 {}",
                    self.snapshot.sessions.len(),
                    self.snapshot.blocked().len(),
                    if self.snapshot.policy.allowlist_enabled {
                        "已开启"
                    } else {
                        "已关闭"
                    }
                )));
                if let Some(login) = self.snapshot.sessions.get(self.index) {
                    let info = &login.client_info;
                    let details = [&info.platform, &info.browser, &info.model]
                        .into_iter()
                        .flatten()
                        .map(|v| readable(v))
                        .collect::<Vec<_>>()
                        .join(" · ");
                    lines.push(Line::from(format!(
                        "设备 {}/{}    {}    {}",
                        self.index + 1,
                        self.len(),
                        login.ip,
                        readable(&login.name)
                    )));
                    lines.push(Line::from(details));
                    lines.push(Line::from(format!("最近访问时间戳 {}", login.last_seen)));
                    if login.confirmation_pending {
                        lines.push(Line::from("原设备等待确认    C 输入手机确认码"));
                    }
                    lines.push(Line::from("U 用量    N 改名    X 撤销登录    B 封禁 IP"));
                } else if let Some(ip) = self
                    .snapshot
                    .blocked()
                    .get(self.index - self.snapshot.sessions.len())
                {
                    lines.push(Line::from(format!("封禁地址 {ip}    B 解封")));
                } else {
                    lines.push(Line::from("暂无登录设备"));
                }
                lines.push(Line::from(""));
                lines.push(Line::from("P 手机配对    A 允许名单    F 手动封禁名单"));
                "↑/↓ 选择    R 刷新    Esc 返回    Q 离开控制台"
            }
            Page::Confirm(prompt, _) => {
                lines.push(Line::from(prompt.as_str()));
                "Y 确认    N / Esc 取消"
            }
            Page::Edit(kind, text) => {
                lines.push(Line::from(match kind {
                    Edit::Approve(_) => "请输入所选手机上显示的六位确认码",
                    Edit::Rename(_) => "设备名称（最多 80 字）",
                    Edit::Allow => "允许名单（IP 用逗号分隔，留空关闭）",
                    Edit::Block => "手动封禁名单（IP 用逗号分隔，留空清除）",
                }));
                if matches!(kind, Edit::Approve(_)) {
                    lines.push(Line::from(format!("{}▏", "•".repeat(text.len()))));
                } else {
                    lines.push(Line::from(format!("{text}▏")));
                }
                "Enter 继续    Esc 取消"
            }
            Page::Origins => {
                lines.push(Line::from("选择已启用的局域网地址，创建一次性配对链接"));
                for (index, origin) in self.origins.iter().enumerate() {
                    lines.push(Line::from(format!(
                        "{} {origin}",
                        if index == self.index { "›" } else { " " }
                    )));
                }
                "↑/↓ 选择    Enter 创建并替换此入口的旧链接    Esc 取消"
            }
            Page::Pair { link, .. } => {
                lines.push(Line::from("在手机打开以下链接。一次有效，五分钟后过期。"));
                lines.push(Line::styled(link.as_str(), Color::Cyan));
                "Esc 撤销并返回"
            }
        };
        (lines, &self.message, help)
    }
}
