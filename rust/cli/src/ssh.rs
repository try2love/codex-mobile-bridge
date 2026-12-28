//! Installation is owned by the foreground terminal. The worker only reads its registry.
use crate::{
    control::access::{self, Operation},
    screen::Action,
};
use anyhow::{Context, Result, ensure};
use bridge_storage::Directory;
use bridge_transport::{
    HelperArtifact, HelperInstallOutcome, install_ssh_helper, safe_confirmation_text,
};
use ratatui::{layout::Rect, text::Line};
use serde::Deserialize;
use std::{
    cell::Cell,
    time::{Duration, Instant},
};
use tokio::task::JoinSet;
use uuid::Uuid;

const REVIEW_TTL: Duration = Duration::from_secs(600);

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Host {
    host_id: String,
    alias: String,
    display_name: String,
}

async fn packaged_helper() -> Result<HelperArtifact> {
    tokio::task::spawn_blocking(|| HelperArtifact::for_package(&std::env::current_exe()?))
        .await?
        .map_err(|_| anyhow::anyhow!("无法核验安装包内的 SSH 助手"))
}

async fn hosts(
    directory: &Directory,
    instance: Uuid,
    helper: &HelperArtifact,
) -> Result<Vec<Host>> {
    let operation = Operation::SshHosts {
        digest: helper.digest().into(),
    };
    let value = access::send(directory, instance, operation).await?;
    let hosts: Vec<Host> = serde_json::from_value(value).context("受管 SSH 主机信息无效")?;
    ensure!(!hosts.is_empty(), "当前 Codex 目录没有登记 SSH 主机");
    Ok(hosts)
}

async fn deploy(
    directory: Directory,
    instance: Uuid,
    reviewed: Host,
    helper: HelperArtifact,
    expires: Instant,
) -> Result<HelperInstallOutcome, &'static str> {
    if packaged_helper().await.as_ref().ok() != Some(&helper) {
        return Err("助手资源已变化，未部署");
    }
    let current = hosts(&directory, instance, &helper)
        .await
        .map_err(|_| "无法复核网关与主机，未部署")?;
    let mut matches = current
        .iter()
        .filter(|host| host.host_id == reviewed.host_id);
    if matches.next() != Some(&reviewed) || matches.next().is_some() {
        return Err("SSH 主机已变化，未部署");
    }
    if Instant::now() >= expires {
        return Err("部署确认已超时，未部署");
    }
    install_ssh_helper(&reviewed.alias, &helper)
        .await
        .map_err(|_| UNKNOWN_RESULT)
}

const UNKNOWN_RESULT: &str = "未确认部署结果，请核对主机和安装包后重新进入";

pub(crate) struct Panel {
    pub instance: Uuid,
    hosts: Vec<Host>,
    index: usize,
    helper: HelperArtifact,
    review: Option<Instant>,
    visible: Cell<bool>,
    // Dropping the view on exit or service replacement cancels the child SSH process.
    installation: JoinSet<Result<HelperInstallOutcome, &'static str>>,
    message: &'static str,
}

impl Panel {
    pub async fn open(directory: &Directory, instance: Uuid) -> Result<Self> {
        let helper = packaged_helper().await?;
        Ok(Self {
            instance,
            hosts: hosts(directory, instance, &helper).await?,
            index: 0,
            helper,
            review: None,
            visible: Cell::new(false),
            installation: JoinSet::new(),
            message: "",
        })
    }

    pub fn tick(&mut self) {
        if let Some(result) = self.installation.try_join_next() {
            self.message = match result {
                Ok(Ok(HelperInstallOutcome::Installed)) => "已安装并验证 SSH 助手",
                Ok(Ok(HelperInstallOutcome::Reused)) => "已验证并复用 SSH 助手",
                Ok(Err(message)) => message,
                Err(_) => UNKNOWN_RESULT,
            };
        }
        if self.review.is_some_and(|expires| Instant::now() >= expires) {
            self.review = None;
            self.message = "部署确认已超时";
        }
    }

    pub fn handle(&mut self, action: Action, directory: &Directory) -> bool {
        if !self.installation.is_empty() {
            return false;
        }
        if let Some(expires) = self.review {
            match action {
                Action::Escape | Action::Input('n' | 'N') => {
                    self.review = None;
                    self.message = "已取消部署";
                }
                Action::Input('y' | 'Y') if self.visible.get() && Instant::now() < expires => {
                    self.review = None;
                    self.message = "正在核验目标与部署结果…";
                    self.installation.spawn(deploy(
                        directory.clone(),
                        self.instance,
                        self.hosts[self.index].clone(),
                        self.helper.clone(),
                        expires,
                    ));
                }
                _ => {}
            }
            return false;
        }
        match action {
            Action::Escape => return true,
            Action::Previous => self.index = self.index.saturating_sub(1),
            Action::Next => self.index = (self.index + 1).min(self.hosts.len() - 1),
            Action::Submit => {
                self.visible.set(false);
                self.review = Some(Instant::now() + REVIEW_TTL);
            }
            _ => return false,
        }
        self.message = "";
        false
    }

    pub fn render(&self, area: Rect) -> (Vec<Line<'_>>, &str, &str) {
        let host = &self.hosts[self.index];
        let mut lines = vec![
            Line::from(format!(
                "受管 SSH 主机 {}/{}",
                self.index + 1,
                self.hosts.len()
            )),
            Line::from(format!(
                "名称    {}",
                safe_confirmation_text(&host.display_name)
            )),
            Line::from(format!("别名    {}", safe_confirmation_text(&host.alias))),
            Line::from(format!("HostId  {}", safe_confirmation_text(&host.host_id))),
        ];
        if !self.installation.is_empty() {
            return (lines, self.message, "Q 离开控制台，部署结果需另行核对");
        }
        if self.review.is_none() {
            return (
                lines,
                self.message,
                "↑/↓ 选择主机    Enter 查看部署信息    Esc 返回",
            );
        }
        let target = self.helper.target();
        lines.extend([
            Line::from(format!(
                "助手    {} {} v{}",
                target.platform(),
                target.architecture(),
                self.helper.version()
            )),
            Line::from("目标    ~/.cache/codex-mobile-bridge/<版本>-<SHA-256>/"),
            Line::from("SHA-256"),
            Line::from(self.helper.digest()),
            Line::from("是否通过 SSH 在目标用户的私有目录安装或复用此助手？"),
        ]);
        // Do not authorize a partially rendered host, alias or digest.
        let visible = usize::from(area.height) >= lines.len() + 2
            && lines
                .iter()
                .all(|line| line.width() + 2 <= usize::from(area.width));
        self.visible.set(visible);
        if !visible {
            return (lines, "请放大终端以显示完整部署信息", "Esc 取消");
        }
        (lines, self.message, "Y 确认部署    N / Esc 取消")
    }
}
