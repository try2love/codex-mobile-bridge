//! The worker resolves the executable, the foreground console selects the project.
use crate::{
    control::access::{self, Operation},
    screen::Action,
};
use anyhow::{Result, ensure};
use bridge_gateway::HarnessCommand;
use bridge_storage::Directory;
use ratatui::text::Line;
use serde::Deserialize;
use uuid::Uuid;

#[derive(Deserialize)]
struct Review {
    id: Uuid,
    state: String,
    executable: String,
    runtime: String,
    workspace: String,
    home: String,
}

pub struct Panel {
    pub instance: Uuid,
    review: Review,
    pending: Option<HarnessCommand>,
    waiting: Option<Uuid>,
    message: String,
}

impl Panel {
    pub async fn open(directory: &Directory, instance: Uuid) -> Result<Self> {
        let request = HarnessCommand::Review {
            workspace: std::env::current_dir()?,
        };
        let review: Review = serde_json::from_value(
            access::send(directory, instance, Operation::Harness(request)).await?,
        )?;
        let action = match review.state.as_str() {
            "stopped" => HarnessCommand::Start { ticket: review.id },
            "starting" | "running" => HarnessCommand::Stop { owner: review.id },
            _ => anyhow::bail!("Harness 实例已退出，请重新检查"),
        };
        Ok(Self {
            instance,
            review,
            pending: Some(action),
            waiting: None,
            message: String::new(),
        })
    }

    pub async fn handle(&mut self, action: Action, directory: &Directory) -> bool {
        if action == Action::Escape {
            return true;
        }
        if matches!(action, Action::Input('y' | 'Y'))
            && let Some(command) = self.pending.take()
        {
            match self.confirm(command, directory).await {
                Ok(Some(id)) => {
                    self.waiting = Some(id);
                    self.message = "正在启动 Harness…".into();
                }
                Ok(None) => self.message = "Harness 已停止".into(),
                Err(error) => self.message = format!("未确认操作结果，请返回后重新检查。{error}"),
            }
        }
        false
    }

    async fn confirm(
        &self,
        command: HarnessCommand,
        directory: &Directory,
    ) -> Result<Option<Uuid>> {
        let starting = matches!(command, HarnessCommand::Start { .. });
        let response = access::send(directory, self.instance, Operation::Harness(command)).await?;
        if starting {
            ensure!(response["state"] == "starting");
            Ok(Some(serde_json::from_value(response["id"].clone())?))
        } else {
            ensure!(response["state"] == "stopped");
            Ok(None)
        }
    }

    pub async fn tick(&mut self, directory: &Directory) {
        let Some(id) = self.waiting else { return };
        let Ok(reply) = access::send(
            directory,
            self.instance,
            Operation::Harness(HarnessCommand::Status),
        )
        .await
        else {
            return;
        };
        if reply["id"] == id.to_string() && reply["state"] == "starting" {
            return;
        }
        self.waiting = None;
        self.message = if reply["id"] == id.to_string() && reply["state"] == "running" {
            "Harness 已启动。登录工作台并刷新页面，打开「Harness 官方 Web」。".into()
        } else if reply["state"] == "failed" {
            "启动失败，请检查 dsh 版本、运行时和项目权限".into()
        } else {
            "实例已变化，请返回后重新检查".into()
        };
    }

    pub fn render(&self) -> (Vec<Line<'_>>, &str, &str) {
        let review = &self.review;
        let (prompt, hint) = match self.pending {
            Some(HarnessCommand::Start { .. }) => (
                "在当前目录启动 Harness 官方 Web？",
                "已登录的设备将能通过网关操作此项目。停止网关也会结束本次任务。",
            ),
            Some(_) => (
                "停止本次 Harness 官方 Web？",
                "确认任务已经结束。停止后所有设备的官方 Web 连接都会断开。",
            ),
            None => (
                "Harness 官方 Web",
                "返回控制台后按 W 可重新查看或停止当前实例。",
            ),
        };
        let mut lines = vec![
            Line::from(prompt),
            Line::from(format!("程序：{}", review.executable)),
        ];
        if review.runtime != review.executable {
            lines.push(Line::from(format!("运行时：{}", review.runtime)));
        }
        lines.extend([
            Line::from(format!("工作目录：{}", review.workspace)),
            Line::from(format!("数据目录：{}", review.home)),
            Line::from(hint),
        ]);
        (
            lines,
            &self.message,
            if self.pending.is_some() {
                "Y 确认    N / Esc 取消"
            } else {
                "Esc 返回"
            },
        )
    }
}
