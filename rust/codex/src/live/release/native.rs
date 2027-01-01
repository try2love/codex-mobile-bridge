use super::{LiveCodexThread, Status, Target};
use crate::{
    Codex, LocalRuntime,
    live::{
        AppServerRequests, active_turn_id, cursor_is_empty, loaded_status, validate_thread_identity,
    },
};
use anyhow::{Context, Result, ensure};
use bridge_app::LiveSession;
use bridge_domain::{
    Delivery, RuntimeOwnerIdentity, ThreadProvenance,
    codex_modes::{ExpectedGoal, GoalChange, GoalStatus},
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, path::Path, time::Duration};

const TIMEOUT: Duration = Duration::from_secs(5);

fn binding(thread: &ThreadProvenance, owner: &RuntimeOwnerIdentity) -> Result<[u8; 32]> {
    // A check uses a fresh proxy but must find the same native process generation.
    Ok(Sha256::digest(serde_json::to_vec(&(thread, owner))?).into())
}

pub(super) async fn check(home: &Path, target: Target, previous: Status) -> Result<Status> {
    let thread = Codex::new(home.to_owned())
        .provenance(target.thread)
        .await?;
    thread.validate_for_attach()?;
    let runtime = LocalRuntime::discover(home)?;
    let connected = runtime.connect_existing(TIMEOUT).await?;
    let result = async {
        let owner = connected.owner.context("缺少原生服务身份")?;
        ensure!(
            binding(&thread, &owner)? == target.binding,
            "原 CLI 执行者已变化"
        );
        let reply = AppServerRequests::request(
            &connected.client,
            "thread/read",
            json!({"threadId":target.thread, "includeTurns":false}),
            TIMEOUT,
        )
        .await?;
        let snapshot = &reply["thread"];
        validate_thread_identity(&thread, snapshot)?;
        runtime.verify_owner(&connected.client, &owner).await?;
        if loaded_status(snapshot)?.is_none() {
            Ok(Status::Released)
        } else {
            // Seeing the thread still loaded cannot undo a confirmed unsubscribe.
            Ok(previous)
        }
    }
    .await;
    connected.client.close().await;
    result
}

pub(super) struct Tasks {
    turn: Option<String>,
    goal: Option<ExpectedGoal>,
    terminals: BTreeMap<String, String>,
    approvals: bool,
}

impl Tasks {
    pub(super) fn busy(&self) -> bool {
        self.turn.is_some() || self.goal.is_some() || !self.terminals.is_empty() || self.approvals
    }
}

fn terminal_ids(reply: &Value) -> Result<BTreeMap<String, String>> {
    let rows = reply["data"].as_array().context("缺少后台任务列表")?;
    ensure!(
        rows.len() <= 64 && cursor_is_empty(reply.get("nextCursor")),
        "后台任务清单不完整"
    );
    let mut result = BTreeMap::new();
    for row in rows {
        let field = |name: &str| {
            row[name]
                .as_str()
                .filter(|id| {
                    !id.trim().is_empty() && id.len() <= 256 && !id.chars().any(char::is_control)
                })
                .map(str::to_owned)
                .context("后台任务身份无效")
        };
        ensure!(
            result
                .insert(field("processId")?, field("itemId")?)
                .is_none(),
            "后台任务身份重复"
        );
    }
    Ok(result)
}

fn settled_status(thread: &Value) -> Result<()> {
    if loaded_status(thread)? == Some("systemError") {
        let last = &thread["turns"][0];
        ensure!(
            matches!(
                last["status"].as_str(),
                Some("completed" | "interrupted" | "failed")
            ) && last["completedAt"].as_i64().is_some(),
            "尚未确认出错的原生任务已结束"
        );
    }
    Ok(())
}

fn acknowledged(reply: &Value) -> bool {
    matches!(
        reply["status"].as_str(),
        Some("unsubscribed" | "notSubscribed" | "notLoaded")
    )
}

impl LiveCodexThread {
    pub(super) fn release_target(&self, login: Option<&str>) -> Result<Option<Target>> {
        // The App owns the shared stdio subscription. CLI hangup must never
        // unsubscribe it or stop the App's tasks when releasing Bridge.
        if self.is_hosted() {
            return Ok(None);
        }
        let Some(key) = self.subscription.lock().unwrap().key_for(login) else {
            return Ok(None);
        };
        self.owner.validate()?;
        Ok(Some(Target {
            key,
            thread: self.thread_id(),
            binding: binding(&self.owner.thread, &self.owner.runtime)?,
        }))
    }

    async fn background_tasks(&self) -> Result<BTreeMap<String, String>> {
        let response = AppServerRequests::request(
            &self.client,
            "thread/backgroundTerminals/list",
            json!({"threadId":self.thread_id(), "limit":64}),
            TIMEOUT,
        )
        .await?;
        terminal_ids(&response)
    }

    pub(super) async fn release_state(&self) -> Result<Tasks> {
        let provenance = Codex::new(self.runtime.home().to_path_buf())
            .provenance(self.thread_id())
            .await?;
        ensure!(provenance == self.owner.thread, "原 CLI 会话归属已变化");
        let thread = self.read_with_latest().await?;
        settled_status(&thread)?;
        let turn = active_turn_id(&thread)?;
        let terminals = self.background_tasks().await?;
        let goal = self
            .read_goal()
            .await?
            .filter(|g| g.status == GoalStatus::Active)
            .map(|g| g.identity());
        let latest = self.read_thread().await?;
        ensure!(latest["status"] == thread["status"], "原生任务状态已变化");
        let approvals = !self.pending_approvals().is_empty()
            || latest["status"]
                .get("activeFlags")
                .is_some_and(|v| !v.as_array().is_some_and(Vec::is_empty));
        Ok(Tasks {
            turn,
            goal,
            terminals,
            approvals,
        })
    }

    pub(super) async fn stop_release_tasks(
        &self,
        tasks: Tasks,
        authorized: &(dyn Fn() -> bool + Sync),
    ) -> Result<()> {
        if let Some(expected) = tasks.goal {
            ensure!(authorized(), "CLI 释放授权已失效");
            ensure!(
                matches!(
                    self.update_goal_locked(&self.owner, GoalChange::Pause { expected })
                        .await,
                    Ok(Delivery::Accepted)
                ),
                "原生目标暂停待确认"
            );
        }
        if let Some(turn) = tasks.turn {
            ensure!(authorized(), "CLI 释放授权已失效");
            ensure!(
                matches!(
                    self.stop_turn_locked(&self.owner, turn).await,
                    Ok(Delivery::Accepted)
                ),
                "原生任务停止待确认"
            );
        }
        for (process, item) in tasks.terminals {
            let current = self.background_tasks().await?;
            let Some(current_item) = current.get(&process) else {
                continue;
            };
            ensure!(current_item == &item, "后台任务已变化");
            self.owner().await?;
            ensure!(authorized(), "CLI 释放授权已失效");
            let result = AppServerRequests::request(
                &self.client,
                "thread/backgroundTerminals/terminate",
                json!({"threadId":self.thread_id(),"processId":process}),
                TIMEOUT,
            )
            .await?;
            ensure!(result["terminated"] == true, "后台任务停止待确认");
        }
        Ok(())
    }

    pub(super) async fn unsubscribe(
        &self,
        authorized: &(dyn Fn() -> bool + Sync),
    ) -> Result<Status> {
        ensure!(!self.release_state().await?.busy(), "原 CLI 仍有任务");
        self.owner().await?;
        ensure!(
            authorized() && self.pending_approvals().is_empty(),
            "原生会话或授权已变化"
        );
        let reply = AppServerRequests::request(
            &self.client,
            "thread/unsubscribe",
            json!({"threadId":self.thread_id()}),
            TIMEOUT,
        )
        .await;
        if !reply.as_ref().is_ok_and(acknowledged) {
            return Ok(Status::Unknown);
        }
        Ok(match self.read_thread().await {
            Ok(thread) if thread["status"]["type"] == "notLoaded" => Status::Released,
            _ => Status::Detached,
        })
    }
}
