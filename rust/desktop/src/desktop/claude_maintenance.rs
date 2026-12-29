use super::{
    Console, claude_operation_fingerprint, claude_owner_response, finish_claude_receipt,
    reserve_claude_receipt, valid_claude_guard,
};
use anyhow::{Context, Result, ensure};
use bridge_providers::{ClaudeCliStore, claude_control::validate_title};
use bridge_storage::ClaudeOperationReceipt as Receipt;
use serde::Deserialize;
use serde_json::Value;
use uuid::Uuid;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Maintenance {
    id: String,
    owner_generation: Uuid,
    operation_id: Uuid,
    session_guard: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Status {
    id: String,
    owner_generation: Uuid,
}

impl Console {
    pub(super) async fn claude_session_read(&self, value: Value, skills: bool) -> Result<Value> {
        let input: Status = serde_json::from_value(value).context("Claude 状态请求无效")?;
        let owner = self
            .claude_live_owner(&input.id, input.owner_generation)
            .await?;
        let id = input.id.clone();
        let snapshot = tokio::task::spawn_blocking(move || {
            ClaudeCliStore::from_environment().control_snapshot(&id)
        })
        .await??;
        let runtime = owner.runtime.lock().await;
        let reply = if skills {
            let skills = runtime.session_skills(&snapshot).await?;
            serde_json::json!({"id":input.id,"ownerGeneration":input.owner_generation,"skills":skills})
        } else {
            serde_json::to_value(runtime.control_state(&snapshot)?)?
        };
        drop(runtime);
        self.claude_live_owner(&input.id, input.owner_generation)
            .await?;
        Ok(reply)
    }

    pub(super) async fn claude_session_rename(&self, mut value: Value) -> Result<Value> {
        let field = value
            .as_object_mut()
            .and_then(|fields| fields.remove("title"))
            .context("Claude 改名请求缺少标题")?;
        let title = field.as_str().context("Claude 改名请求无效")?;
        validate_title(title)?;
        self.claude_session_maintenance(value, Some(title.trim()))
            .await
    }

    pub(super) async fn claude_session_maintenance(
        &self,
        value: Value,
        title: Option<&str>,
    ) -> Result<Value> {
        let input: Maintenance =
            serde_json::from_value(value).context("Claude 会话操作请求无效")?;
        ensure!(
            valid_claude_guard(&input.session_guard),
            "Claude 会话校验信息无效"
        );
        let _write = self.acquire_write_gate().await;
        let owner = self
            .claude_live_owner(&input.id, input.owner_generation)
            .await?;
        let session = owner.session_uuid;
        let operation = input.operation_id;
        let (kind, success) = if title.is_some() {
            ("rename", "confirmed")
        } else {
            ("compact", "accepted")
        };
        let fingerprint = claude_operation_fingerprint(
            session,
            Some(input.owner_generation),
            kind,
            Some(&owner.profile_identity),
            Some(&input.session_guard),
            title,
        )?;
        let result = |status, replayed| {
            claude_owner_response(session, input.owner_generation, operation, status, replayed)
        };
        match reserve_claude_receipt(self.receipts.clone(), session, operation, kind, fingerprint)
            .await?
        {
            Receipt::Accepted => return Ok(result(success, true)),
            Receipt::Rejected => return Ok(result("rejected", true)),
            Receipt::Unknown => return Ok(result("unknown", false)),
            Receipt::Reserved => {}
        }
        let runtime = owner.runtime.lock().await;
        let store = ClaudeCliStore::from_environment();
        let id = input.id;
        let current = store.clone();
        let snapshot = tokio::task::spawn_blocking(move || current.control_snapshot(&id)).await?;
        let (outcome, status) = match snapshot {
            Ok(before) if before.guard() == input.session_guard => {
                let submitted = match title {
                    Some(title) => {
                        runtime
                            .rename_session(&store, &before, operation, title)
                            .await
                    }
                    None => runtime.compact_session(&before, operation).await,
                };
                match submitted {
                    Ok(true) => (Receipt::Accepted, success),
                    Ok(false) => (Receipt::Rejected, "rejected"),
                    Err(_) => return Ok(result("unknown", false)),
                }
            }
            _ => (Receipt::Rejected, "rejected"),
        };
        finish_claude_receipt(
            self.receipts.clone(),
            session,
            operation,
            kind,
            fingerprint,
            outcome,
        )
        .await?;
        Ok(result(status, false))
    }
}
