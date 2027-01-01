//! Forks include the selected completed turn. Editing a fork is a separate
//! operation after attaching the verified child.
use super::{
    AppServerRequests, LiveCodexThread, can_start_turn, check_inactive_goal,
    validate_thread_identity,
};
use crate::{Codex, creation::confirmed_provider, turns};
use anyhow::{Context, Result, ensure};
use bridge_app::{DispatchFailure, LiveSession};
use bridge_domain::{
    CodexOwnerIdentity, HistoryOutcome, HistoryPhase, HistoryRole, HistoryRow, Source,
    ThreadProvenance, valid_codex_turn_id,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{path::Path, time::Duration};
use uuid::Uuid;

const READ_TIMEOUT: Duration = Duration::from_secs(5);

pub struct ForkPoint {
    turn: String,
    target: Target,
}

enum Target {
    Answer { message: String, body_hash: String },
    Input([u8; 32]),
}

impl ForkPoint {
    pub fn from_row(row: &HistoryRow) -> Option<Self> {
        if !matches!(row.context.outcome, Some(HistoryOutcome::Completed))
            || !valid_codex_turn_id(&row.turn_id)
            || !valid_codex_turn_id(&row.id)
            || row.text.is_empty()
        {
            return None;
        }
        let target = match row.role {
            HistoryRole::Assistant if matches!(row.phase, Some(HistoryPhase::FinalAnswer)) => {
                Target::Answer {
                    message: row.id.clone(),
                    body_hash: row.body_hash.clone()?,
                }
            }
            HistoryRole::User => Target::Input(row.context.user_input_hash?),
            _ => return None,
        };
        Some(Self {
            turn: row.turn_id.clone(),
            target,
        })
    }

    pub fn is_input(&self) -> bool {
        matches!(self.target, Target::Input(_))
    }

    pub(super) async fn input(
        &self,
        client: &impl AppServerRequests,
        thread: Uuid,
    ) -> Result<Value> {
        let Target::Input(hash) = self.target else {
            anyhow::bail!("只能编辑用户消息")
        };
        let input = turns::original_input(client, thread, &self.turn).await?;
        super::edit::check_input(&input, hash)?;
        Ok(input)
    }

    pub fn turn(&self) -> &str {
        &self.turn
    }

    async fn verify(&self, client: &impl AppServerRequests, thread: Uuid) -> Result<()> {
        turns::require_completed(client, thread, &self.turn).await?;
        let Target::Answer { message, body_hash } = &self.target else {
            self.input(client, thread).await?;
            let latest = turns::latest(client, thread, READ_TIMEOUT).await?;
            ensure!(
                latest[0]["id"].as_str().is_some_and(|id| id != self.turn),
                "最后一轮应在原会话编辑"
            );
            return Ok(());
        };
        let page = client
            .request(
                "thread/items/list",
                json!({"threadId":thread,"turnId":self.turn,"sortDirection":"desc","limit":1,
                "deferImages":true,"deferOutput":{"commandExecution":true,"mcpToolCall":true}}),
                READ_TIMEOUT,
            )
            .await?;
        let rows = page["data"].as_array().context("原生回复缺失")?;
        ensure!(
            rows.len() == 1 && rows[0]["turnId"] == self.turn,
            "原生回复归属已变化"
        );
        let item = &rows[0]["item"];
        let text = item["text"].as_str().context("原生回复正文缺失")?;
        ensure!(
            item["type"] == "agentMessage"
                && item["phase"] == "final_answer"
                && item["id"] == *message
                && item["questions"].is_null()
                && hex::encode(&Sha256::digest(text.as_bytes())[..12]) == *body_hash,
            "原生最终回复已变化"
        );
        Ok(())
    }
}

fn fork_params(source: &ThreadProvenance, point: &ForkPoint) -> Value {
    json!({"threadId":source.thread_id,"lastTurnId":point.turn,"excludeTurns":true,
        "cwd":source.cwd.as_str(),"threadSource":"cli"})
}

fn child_identity(
    source: &ThreadProvenance,
    result: &Value,
    model: &str,
) -> Result<ThreadProvenance> {
    let child = &result["thread"];
    let id = Uuid::parse_str(child["id"].as_str().context("缺少分支标识")?)?;
    ensure!(
        !id.is_nil()
            && id != source.thread_id
            && child["forkedFromId"] == source.thread_id.to_string()
            && child["threadSource"] == "cli"
            && child["ephemeral"] == false
            && child["attachedToThreadId"].is_null()
            && child["parentThreadId"].is_null()
            && result["model"] == model
            && child["model"] == model
            && confirmed_provider(result, Path::new(source.cwd.as_str()))? == source.provider
            && can_start_turn(child),
        "分支来源或配置未确认"
    );
    let expected = ThreadProvenance {
        thread_id: id,
        source: Source::Cli,
        ..source.clone()
    };
    validate_thread_identity(&expected, child)?;
    Ok(expected)
}

impl LiveCodexThread {
    pub async fn fork_turn(
        &self,
        expected: &CodexOwnerIdentity,
        account: &str,
        point: &ForkPoint,
        authorized: impl Fn() -> bool,
    ) -> Result<Uuid, DispatchFailure> {
        let _operation = self.operation.lock().await;
        let index = Codex::new(self.runtime.home().to_owned());
        let prepare = async {
            ensure!(
                expected == &self.owner && !self.is_hosted() && authorized(),
                "分支来源已变化"
            );
            ensure!(
                index.provenance(self.thread_id()).await? == expected.thread,
                "分支来源索引已变化"
            );
            let snapshot = self.read_thread().await?;
            ensure!(
                can_start_turn(&snapshot)
                    && snapshot["historyMode"] == "paginated"
                    && snapshot["ephemeral"] == false
                    && self.pending_approvals().is_empty(),
                "当前会话不可分支"
            );
            let model = snapshot["model"]
                .as_str()
                .filter(|name| crate::catalog::valid_model_id(name))
                .context("模型未确认")?;
            point.verify(&self.client, self.thread_id()).await?;
            check_inactive_goal(&self.client, self.thread_id(), READ_TIMEOUT).await?;
            ensure!(self.joined_account().await? == account, "分支账号已变化");
            let latest = self.read_thread().await?;
            ensure!(
                can_start_turn(&latest)
                    && latest["model"] == model
                    && self.pending_approvals().is_empty()
                    && self.owner().await? == *expected
                    && authorized(),
                "会话状态或权限已变化"
            );
            Ok(model.to_owned())
        };
        let model = tokio::time::timeout(Duration::from_secs(30), prepare)
            .await
            .map_err(|error| DispatchFailure::NotSent(error.into()))?
            .map_err(DispatchFailure::NotSent)?;
        // An error after dispatch can leave a real, persisted fork behind.
        let result = self
            .client
            .request(
                expected.proxy_generation,
                "thread/fork",
                fork_params(&expected.thread, point),
                Duration::from_secs(30),
                None,
            )
            .await
            .map_err(|error| DispatchFailure::Unknown(error.into()))?;
        let child =
            child_identity(&expected.thread, &result, &model).map_err(DispatchFailure::Unknown)?;
        let confirmed = async {
            let turns = turns::latest(&self.client, child.thread_id, READ_TIMEOUT).await?;
            ensure!(
                turns[0]["id"] == point.turn && turns[0]["status"] == "completed",
                "分支截断位置未确认"
            );
            ensure!(
                index.provenance(child.thread_id).await? == child,
                "分支索引未确认"
            );
            ensure!(
                self.joined_account().await? == account && self.owner().await? == *expected,
                "分支账号或原生进程已变化"
            );
            Ok::<(), anyhow::Error>(())
        }
        .await;
        // The existing Web flow explicitly reconnects when the user selects
        // the child. Only release our new subscription on this exact proxy.
        let release = self
            .client
            .request(
                expected.proxy_generation,
                "thread/unsubscribe",
                json!({"threadId":child.thread_id}),
                READ_TIMEOUT,
                None,
            )
            .await;
        confirmed.map_err(DispatchFailure::Unknown)?;
        if !release.is_ok_and(|v| {
            matches!(
                v["status"].as_str(),
                Some("unsubscribed" | "notSubscribed" | "notLoaded")
            )
        }) {
            return Err(DispatchFailure::Unknown(anyhow::anyhow!(
                "分支订阅释放未确认"
            )));
        }
        Ok(child.thread_id)
    }
}
