//! Collaboration and goal controls use only the already joined app-server.
use super::{AppServerError, LiveCodexThread, SETTINGS_CONFIRMATION_TIMEOUT, dispatch_failure};
use crate::catalog::{valid_effort, valid_model_id};
use anyhow::{Context, Result, ensure};
use bridge_app::{DispatchFailure, LiveSession};
use bridge_domain::{
    CodexOwnerIdentity, Delivery, Source,
    codex_modes::{CollaborationMode, ExpectedGoal, GoalChange, GoalStatus, valid_objective},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::time::Duration;
use uuid::Uuid;

const READ_TIMEOUT: Duration = Duration::from_secs(4);
const WRITE_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Goal {
    thread_id: Uuid,
    objective: String,
    pub status: GoalStatus,
    created_at: i64,
    updated_at: i64,
    token_budget: Option<u64>,
    tokens_used: u64,
    time_used_seconds: u64,
}

impl Goal {
    pub fn identity(&self) -> ExpectedGoal {
        ExpectedGoal {
            objective: self.objective.clone(),
            status: self.status,
            created_at: self.created_at,
        }
    }
}

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkModes {
    pub plan: bool,
    pub collaboration_mode: Option<CollaborationMode>,
    pub goal_available: bool,
    pub goal: Option<Goal>,
}

fn supports_modes(reply: &Value) -> bool {
    let Some(rows) = reply["data"].as_array() else {
        return false;
    };
    ["default", "plan"]
        .iter()
        .all(|name| rows.iter().any(|row| row["mode"] == *name))
}

fn collaboration(mode: CollaborationMode, thread: &Value) -> Result<Value> {
    let model = thread["model"]
        .as_str()
        .filter(|value| valid_model_id(value))
        .context("无法核实当前会话模型")?;
    let effort = &thread["reasoningEffort"];
    ensure!(
        effort.is_null() || effort.as_str().is_some_and(valid_effort),
        "推理强度无效"
    );
    // An explicit preset overrides turn-level settings. Reuse this thread's
    // values, including an unset effort, and request Codex's built-in prompt.
    Ok(json!({"mode":mode, "settings":{
        "model":model, "reasoning_effort":effort, "developer_instructions":null
    }}))
}

fn parse_goal(thread: Uuid, reply: &Value) -> Result<Option<Goal>> {
    let value = reply.get("goal").context("原生目标响应缺失")?;
    if value.is_null() {
        return Ok(None);
    }
    let goal: Goal = serde_json::from_value(value.clone())?;
    ensure!(
        goal.thread_id == thread
            && valid_objective(&goal.objective)
            && goal.created_at > 0
            && goal.updated_at >= goal.created_at,
        "原生目标与当前会话不匹配"
    );
    Ok(Some(goal))
}

fn mutation(
    thread: Uuid,
    change: &GoalChange,
    current: Option<&Goal>,
) -> Result<(&'static str, Value)> {
    ensure!(
        change.allowed(current.map(Goal::identity).as_ref()),
        "目标状态已变化，请刷新后重试"
    );
    let mut params = json!({"threadId":thread, "origin":"user"});
    match change {
        GoalChange::Cancel { .. } => return Ok(("thread/goal/clear", params)),
        GoalChange::Create { objective } => {
            params["objective"] = json!(objective.trim());
            params["status"] = json!("active");
        }
        GoalChange::Edit { objective, .. } => {
            params["objective"] = json!(objective.trim());
            params["status"] = json!("paused");
            params["tokenBudget"] = json!(current.and_then(|goal| goal.token_budget));
        }
        GoalChange::Pause { .. } => params["status"] = json!("paused"),
        GoalChange::Resume { .. } => params["status"] = json!("active"),
    }
    Ok(("thread/goal/set", params))
}

impl LiveCodexThread {
    async fn has_modes(&self) -> Result<bool> {
        if !matches!(self.owner.thread.source, Source::Cli | Source::Ide) {
            return Ok(false);
        }
        self.mode_support
            .get_or_try_init(|| async {
                match self
                    .client
                    .request(
                        self.owner.proxy_generation,
                        "collaborationMode/list",
                        json!({}),
                        READ_TIMEOUT,
                        None,
                    )
                    .await
                {
                    Ok(value) => Ok(supports_modes(&value)),
                    Err(AppServerError::Server {
                        code: Some(-32601), ..
                    }) => Ok(false),
                    Err(error) => Err(error.into()),
                }
            })
            .await
            .copied()
    }

    pub(super) async fn select_mode(
        &self,
        requested: Option<CollaborationMode>,
    ) -> Result<Option<CollaborationMode>> {
        let Some(mode) = requested else {
            return Ok(None);
        };
        ensure!(self.has_modes().await?, "此会话不支持当前协作模式协议");
        Ok(Some(mode))
    }

    pub(super) fn turn_mode(&self, mode: CollaborationMode, thread: &Value) -> Result<Value> {
        ensure!(
            super::can_start_turn(thread) && self.pending_approvals().is_empty(),
            "请等待当前任务或审批结束"
        );
        collaboration(mode, thread)
    }

    pub(super) async fn read_goal(&self) -> Result<Option<Goal>> {
        let result = self
            .client
            .request(
                self.owner.proxy_generation,
                "thread/goal/get",
                json!({"threadId": self.thread_id()}),
                READ_TIMEOUT,
                None,
            )
            .await?;
        parse_goal(self.thread_id(), &result)
    }

    pub async fn work_modes(&self) -> Result<WorkModes> {
        let _operation = self.operation.lock().await;
        let thread = self.read_thread().await?;
        if thread["status"]["type"] == "systemError" {
            return Ok(WorkModes::default());
        }
        ensure!(
            matches!(thread["status"]["type"].as_str(), Some("idle" | "active")),
            "会话已断开"
        );
        if !self.has_modes().await? || collaboration(CollaborationMode::Default, &thread).is_err() {
            return Ok(WorkModes::default());
        }
        let goal = self.read_goal().await;
        self.owner().await?;
        Ok(WorkModes {
            plan: true,
            collaboration_mode: self.settings_updates.borrow().mode,
            goal_available: goal.is_ok(),
            goal: goal.ok().flatten(),
        })
    }

    // Active goals can start a native turn immediately. Confirm Default before
    // authorizing one, without injecting a second user message into its history.
    async fn prepare_activation(&self, thread: &Value) -> Result<()> {
        let mode = self.turn_mode(CollaborationMode::Default, thread)?;
        let mut updates = self.settings_updates.subscribe();
        let current = updates.borrow_and_update().clone();
        if current.mode == Some(CollaborationMode::Default) {
            return Ok(());
        }
        let reply = self
            .client
            .request(
                self.owner.proxy_generation,
                "thread/settings/update",
                json!({"threadId": self.thread_id(), "collaborationMode":mode}),
                WRITE_TIMEOUT,
                None,
            )
            .await?;
        crate::app_server::verify_empty_reply(&reply)?;
        tokio::time::timeout(
            SETTINGS_CONFIRMATION_TIMEOUT,
            updates.wait_for(|state| {
                state.revision > current.revision && state.mode == Some(CollaborationMode::Default)
            }),
        )
        .await??;
        Ok(())
    }

    async fn goal_request(
        &self,
        expected: &CodexOwnerIdentity,
        change: &GoalChange,
    ) -> Result<(&'static str, Value)> {
        ensure!(
            &self.owner().await? == expected && self.has_modes().await?,
            "当前会话不支持目标模式"
        );
        let thread = self.read_thread().await?;
        ensure!(
            matches!(thread["status"]["type"].as_str(), Some("idle" | "active")),
            "会话已断开"
        );
        let current = self.read_goal().await?;
        let request = mutation(self.thread_id(), change, current.as_ref())?;
        if change.activates() {
            self.prepare_activation(&thread).await?;
            let latest = self.read_thread().await?;
            ensure!(
                self.turn_mode(CollaborationMode::Default, &latest)?
                    == collaboration(CollaborationMode::Default, &thread)?,
                "会话模型或推理强度已变化"
            );
            let refreshed = self.read_goal().await?;
            ensure!(
                current.as_ref().map(Goal::identity) == refreshed.as_ref().map(Goal::identity)
                    && self.settings_updates.borrow().mode == Some(CollaborationMode::Default),
                "会话模式或目标已变化"
            );
        }
        ensure!(&self.owner().await? == expected, "会话归属已变化");
        Ok(request)
    }

    pub(super) async fn dispatch_goal(
        &self,
        expected: &CodexOwnerIdentity,
        change: GoalChange,
    ) -> Result<Delivery, DispatchFailure> {
        let _operation = self.operation.lock().await;
        self.update_goal_locked(expected, change).await
    }

    pub(super) async fn update_goal_locked(
        &self,
        expected: &CodexOwnerIdentity,
        change: GoalChange,
    ) -> Result<Delivery, DispatchFailure> {
        let (method, params) = self
            .goal_request(expected, &change)
            .await
            .map_err(DispatchFailure::NotSent)?;
        let response = self
            .client
            .request(
                self.owner.proxy_generation,
                method,
                params,
                WRITE_TIMEOUT,
                None,
            )
            .await
            .map_err(dispatch_failure)?;
        let acknowledged = match change {
            GoalChange::Cancel { .. } => response["cleared"] == true,
            _ => parse_goal(self.thread_id(), &response)
                .is_ok_and(|goal| change.confirmed(goal.as_ref().map(Goal::identity).as_ref())),
        };
        if !acknowledged {
            return Ok(Delivery::Unknown);
        }
        let latest = self.read_goal().await.map_err(DispatchFailure::Unknown)?;
        let owner = self.owner().await.map_err(DispatchFailure::Unknown)?;
        if &owner != expected || !change.confirmed(latest.as_ref().map(Goal::identity).as_ref()) {
            return Ok(Delivery::Unknown);
        }
        Ok(Delivery::Accepted)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn work_modes_require_both_presets_and_only_forward_native_thread_settings() {
        for invalid in [
            json!({}),
            json!({"data":[{"name":"Plan"},{"mode":"default"}]}),
            json!({"data":[{"mode":"plan"}]}),
        ] {
            assert!(!supports_modes(&invalid));
        }
        assert!(supports_modes(
            &json!({"data":[{"mode":"plan"},{"mode":"default"}]})
        ));
        let thread = json!({"model":"current/model", "reasoningEffort":"high", "approvalPolicy":"never",
            "developer_instructions":"private", "modelProvider":"native"});
        for mode in [CollaborationMode::Default, CollaborationMode::Plan] {
            assert_eq!(
                collaboration(mode, &thread).unwrap(),
                json!({"mode":mode,
                "settings":{"model":"current/model","reasoning_effort":"high","developer_instructions":null}})
            );
            assert!(collaboration(mode, &json!({"model":""})).is_err());
            assert!(collaboration(mode, &json!({"model":"m","reasoningEffort":{}})).is_err());
        }
    }

    #[test]
    fn goal_mutations_require_the_rendered_identity_and_preserve_native_budget() -> Result<()> {
        let thread = Uuid::new_v4();
        let reply = json!({"goal":{"threadId":thread,"objective":"first","status":"paused",
            "tokenBudget":500,"tokensUsed":10,"timeUsedSeconds":2,"createdAt":7,"updatedAt":8,"internal":"omit"}});
        assert!(parse_goal(Uuid::new_v4(), &reply).is_err());
        assert!(parse_goal(thread, &json!({})).is_err());
        let goal = parse_goal(thread, &reply)?.unwrap();
        assert!(json!(goal).get("internal").is_none());
        let expected = goal.identity();
        let edit = GoalChange::Edit {
            expected: expected.clone(),
            objective: " edited ".into(),
        };
        let (method, params) = mutation(thread, &edit, Some(&goal))?;
        assert_eq!(method, "thread/goal/set");
        assert_eq!(
            params,
            json!({"threadId":thread,"origin":"user","status":"paused","objective":"edited","tokenBudget":500})
        );
        assert!(!edit.confirmed(Some(&expected)));
        assert!(
            mutation(
                thread,
                &GoalChange::Create {
                    objective: "next".into()
                },
                Some(&goal)
            )
            .is_err()
        );
        assert!(
            mutation(
                thread,
                &GoalChange::Pause {
                    expected: expected.clone()
                },
                Some(&goal)
            )
            .is_err()
        );
        let resume = GoalChange::Resume {
            expected: expected.clone(),
        };
        assert!(mutation(thread, &resume, Some(&goal)).is_ok());
        let stale = ExpectedGoal {
            created_at: 6,
            ..expected.clone()
        };
        assert!(mutation(thread, &GoalChange::Cancel { expected: stale }, Some(&goal)).is_err());
        let cancel = GoalChange::Cancel { expected };
        assert_eq!(
            mutation(thread, &cancel, Some(&goal))?,
            (
                "thread/goal/clear",
                json!({"threadId":thread,"origin":"user"})
            )
        );
        assert!(cancel.confirmed(None));
        Ok(())
    }
}
