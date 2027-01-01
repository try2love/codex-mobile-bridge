use crate::{
    control::{
        access::{self, Operation},
        cloud::{Action as Command, Entry, Mode, Row, validate_profiles},
        private_lock,
    },
    screen::{Action, field},
};
use anyhow::{Result, ensure};
use bridge_gateway::{CloudEnrollment, CloudRegistration};
use bridge_storage::Directory;
use ratatui::text::Line;
use rustix::fs::{FlockOperation, flock};
use uuid::Uuid;
use zeroize::Zeroizing;

struct Login {
    previous: Option<Entry>,
    origin: String,
    user: String,
    password: Zeroizing<String>,
    field: usize,
}

enum Page {
    List,
    Login(Login),
    Confirm(Entry, Mode),
}

pub struct Panel {
    pub instance: Uuid,
    rows: Vec<Row>,
    selected: usize,
    page: Page,
    message: String,
}

impl Panel {
    pub async fn open(directory: &Directory, instance: Uuid) -> Result<Self> {
        let mut panel = Self {
            instance,
            rows: Vec::new(),
            selected: 0,
            page: Page::List,
            message: String::new(),
        };
        panel.refresh(directory).await?;
        Ok(panel)
    }

    pub fn editing(&self) -> bool {
        matches!(self.page, Page::Login(_))
    }

    async fn refresh(&mut self, directory: &Directory) -> Result<()> {
        let value = access::send(directory, self.instance, Operation::Cloud(Command::List)).await?;
        self.rows = serde_json::from_value(value)?;
        self.selected = self.selected.min(self.rows.len().saturating_sub(1));
        Ok(())
    }

    async fn update(&self, directory: &Directory, command: Command) -> Result<Entry> {
        let value = access::send(directory, self.instance, Operation::Cloud(command)).await?;
        Ok(serde_json::from_value(value)?)
    }

    async fn reserve_device(
        &self,
        directory: &Directory,
        login: &mut CloudRegistration,
        previous: Option<Entry>,
    ) -> Result<Entry> {
        let command = if let Some(expected) = previous {
            login.reuse_device(&expected.profile).await?;
            Command::Change {
                expected,
                mode: Mode::SignedOut,
            }
        } else {
            let existing = self.rows.iter().map(|row| &row.entry.profile);
            validate_profiles(existing.chain(std::iter::once(login.profile())))?;
            login.save_new_key().await?;
            Command::Add(login.profile().clone())
        };
        // Persist the identity before enrollment so a lost reply never allocates
        // a second gateway for the same account.
        self.update(directory, command).await
    }

    async fn apply(&mut self, directory: &Directory, page: Page) -> Result<String> {
        let lock = private_lock(&directory.root().join("cloud-web-edit.lock"))?;
        ensure!(
            flock(&lock, FlockOperation::NonBlockingLockExclusive).is_ok(),
            "另一控制台正在管理云账号"
        );
        match page {
            Page::Login(form) => {
                // A different console may have changed the list while the login
                // form was open. Re-read it inside the edit lock before key storage.
                self.refresh(directory).await?;
                if let Some(previous) = &form.previous {
                    ensure!(
                        self.rows.iter().any(|row| row.entry == *previous),
                        "云账号状态已变化，请刷新"
                    );
                }
                let mut login =
                    CloudRegistration::login(&form.origin, &form.user, &form.password).await?;
                drop(form.password);
                let expected = match self
                    .reserve_device(directory, &mut login, form.previous)
                    .await
                {
                    Ok(entry) => entry,
                    Err(error) => {
                        if login.cancel().await.is_err() {
                            anyhow::bail!("{error}。本次临时登录的云端退出回执未确认");
                        }
                        return Err(error);
                    }
                };
                let enrollment = login.finish().await?;
                self.update(
                    directory,
                    Command::Change {
                        expected,
                        mode: Mode::Disabled,
                    },
                )
                .await?;
                match enrollment {
                    CloudEnrollment::Confirmed => Ok("登记成功，按 W 审核并开启网页访问".into()),
                    CloudEnrollment::PreviousLogoutUnconfirmed => Ok(
                        "登记成功，网页访问已关闭。旧会话退出未确认，请核对云账号的登录会话".into(),
                    ),
                }
            }
            Page::Confirm(expected, mode) => {
                let changed = self
                    .update(directory, Command::Change { expected, mode })
                    .await?;
                match mode {
                    Mode::Enabled => Ok("正在连接，按 R 刷新连接状态".into()),
                    Mode::Disabled => Ok("网页访问已关闭".into()),
                    Mode::SignedOut => {
                        changed.profile.logout().await?;
                        Ok("已退出云账号，设备密钥保留在系统密钥环中".into())
                    }
                }
            }
            Page::List => Ok(String::new()),
        }
    }

    fn login(&mut self, previous: Option<Entry>) {
        let origin = previous
            .as_ref()
            .map(|row| row.profile.origin.clone())
            .unwrap_or_default();
        self.page = Page::Login(Login {
            field: usize::from(previous.is_some()),
            previous,
            origin,
            user: String::new(),
            password: Zeroizing::new(String::new()),
        });
        self.message.clear();
    }

    fn select(&mut self, action: Action) {
        let entry = self.rows.get(self.selected).map(|r| r.entry.clone());
        match (action, entry) {
            (Action::Previous, _) => self.selected = self.selected.saturating_sub(1),
            (Action::Next, _) if self.selected + 1 < self.rows.len() => self.selected += 1,
            (Action::Input('a' | 'A'), _) => self.login(None),
            (Action::Input('l' | 'L'), Some(row)) if row.mode != Mode::Enabled => {
                self.login(Some(row))
            }
            (Action::Input('w' | 'W'), Some(row)) if row.mode != Mode::SignedOut => {
                let mode = if row.mode == Mode::Enabled {
                    Mode::Disabled
                } else {
                    Mode::Enabled
                };
                self.page = Page::Confirm(row, mode);
            }
            (Action::Input('x' | 'X'), Some(row)) => {
                self.page = Page::Confirm(row, Mode::SignedOut)
            }
            _ => (),
        }
    }

    pub async fn handle(&mut self, action: Action, directory: &Directory) -> bool {
        if action == Action::Escape {
            if matches!(self.page, Page::List) {
                return true;
            }
            self.page = Page::List;
            self.message.clear();
            return false;
        }
        match &mut self.page {
            Page::List if !matches!(action, Action::Input('r' | 'R')) => {
                self.select(action);
                return false;
            }
            Page::Login(form) if action != Action::Submit || form.field != 2 => {
                let value = match form.field {
                    0 => &mut form.origin,
                    1 => &mut form.user,
                    _ => &mut *form.password,
                };
                match action {
                    Action::Input(c) if !c.is_control() && value.len() < 2048 => value.push(c),
                    Action::Backspace => {
                        value.pop();
                    }
                    Action::Previous if form.field > usize::from(form.previous.is_some()) => {
                        form.field -= 1
                    }
                    Action::Next | Action::Submit if form.field < 2 => form.field += 1,
                    _ => (),
                }
                return false;
            }
            Page::Confirm(_, _) if !matches!(action, Action::Input('y' | 'Y')) => return false,
            _ => (),
        }
        let page = std::mem::replace(&mut self.page, Page::List);
        let adding = matches!(&page, Page::Login(form) if form.previous.is_none());
        let result = self.apply(directory, page).await;
        if adding && result.is_ok() {
            self.selected = self.rows.len();
        }
        self.message = result.unwrap_or_else(|error| error.to_string());
        if self.refresh(directory).await.is_err() {
            self.rows.clear();
            self.message = "未确认网关状态，按 R 重新读取".into();
        }
        false
    }

    pub fn render(&self) -> (Vec<Line<'_>>, &str, &str) {
        let mut lines = vec![Line::from("云账号网页访问")];
        let help = match &self.page {
            Page::Login(form) => {
                lines.extend([
                    field("账号服务 HTTPS 地址", &form.origin, form.field == 0, false),
                    field("账号", &form.user, form.field == 1, false),
                    field("密码", &form.password, form.field == 2, true),
                    Line::from("仅向上方服务登录并登记设备。设备凭据保存到 Linux 系统密钥环。"),
                ]);
                "上下键选择  Enter 下一项或登记  Esc 取消"
            }
            Page::Confirm(row, mode) => {
                lines.push(Line::from(format!("账号服务  {}", row.profile.origin)));
                lines.push(Line::from(format!("账号  {}", row.profile.account_id)));
                lines.push(Line::from(format!("网页  {}", row.profile.web_origin)));
                lines.push(Line::from(match mode {
                    Mode::Enabled => {
                        "允许此云账号通过网页访问网关？云服务能读取网页内容，网关重启后自动连接。"
                    }
                    Mode::Disabled => "关闭此账号的网页访问并断开连接？",
                    Mode::SignedOut => "断开网页访问，清除本机令牌并退出此云账号？",
                }));
                "Y 确认  Esc 取消"
            }
            Page::List => {
                if let Some(row) = self.rows.get(self.selected) {
                    let p = &row.entry.profile;
                    lines.push(Line::from(format!(
                        "{} / {}  {}",
                        self.selected + 1,
                        self.rows.len(),
                        p.origin
                    )));
                    lines.push(Line::from(format!("账号  {}", p.account_id)));
                    lines.push(Line::from(format!("电脑  {}", p.gateway_id)));
                    lines.push(Line::from(format!("网页  {}", p.web_origin)));
                    lines.push(Line::from(match row.state.as_str() {
                        "disabled" => "网页访问已关闭",
                        "signed-out" => "需要登录",
                        "connecting" => "正在连接",
                        "online" => "已连接",
                        _ => "无法连接，请关闭网页访问后核对 VNT、系统密钥环和账号",
                    }));
                } else {
                    lines.push(Line::from("按 A 登录云账号并登记本机"));
                }
                "↑↓ 选择  A 新增  L 重新登录  W 网页开关  X 退出账号  R 刷新  Esc 返回"
            }
        };
        (lines, &self.message, help)
    }
}
