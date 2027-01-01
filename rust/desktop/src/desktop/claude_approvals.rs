use super::{
    Console, claude_operation_fingerprint, claude_owner_response, finish_claude_receipt,
    reserve_claude_receipt,
};
use anyhow::{Context, Result, ensure};
use bridge_providers::ClaudeApprovalResponse;
use bridge_storage::ClaudeOperationReceipt;
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct List {
    id: String,
    owner_generation: Uuid,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Respond {
    id: String,
    owner_generation: Uuid,
    operation_id: Uuid,
    response: ClaudeApprovalResponse,
}

impl Console {
    pub(super) async fn claude_session_approvals(&self, value: Value) -> Result<Value> {
        let input: List = serde_json::from_value(value).context("Claude 审批列表请求无效")?;
        let owner = self
            .claude_live_owner(&input.id, input.owner_generation)
            .await?;
        let requests = owner
            .runtime
            .lock()
            .await
            .approvals(input.owner_generation)
            .await?;
        self.claude_live_owner(&input.id, input.owner_generation)
            .await?;
        Ok(
            json!({"sessionUuid":owner.session_uuid,"ownerGeneration":input.owner_generation,"requests":requests}),
        )
    }

    pub(super) async fn claude_session_respond(&self, value: Value) -> Result<Value> {
        let input: Respond = serde_json::from_value(value).context("Claude 审批决定无效")?;
        ensure!(!input.operation_id.is_nil(), "Claude 操作标识无效");
        let intent = serde_json::to_string(&input.response)?;
        ensure!(intent.len() <= 128 * 1024, "Claude 审批回答过长");
        let _write = self.acquire_write_gate().await;
        let owner = self
            .claude_live_owner(&input.id, input.owner_generation)
            .await?;
        let fingerprint = claude_operation_fingerprint(
            owner.session_uuid,
            Some(input.owner_generation),
            "respond",
            Some(&owner.profile_identity),
            Some(&owner.session_guard),
            Some(&intent),
        )?;
        let result = |status, replayed| {
            claude_owner_response(
                owner.session_uuid,
                input.owner_generation,
                input.operation_id,
                status,
                replayed,
            )
        };
        match reserve_claude_receipt(
            self.receipts.clone(),
            owner.session_uuid,
            input.operation_id,
            "respond",
            fingerprint,
        )
        .await?
        {
            ClaudeOperationReceipt::Accepted => return Ok(result("accepted", true)),
            ClaudeOperationReceipt::Rejected => return Ok(result("rejected", true)),
            ClaudeOperationReceipt::Unknown => return Ok(result("unknown", false)),
            ClaudeOperationReceipt::Reserved => {}
        }
        let outcome = owner
            .runtime
            .lock()
            .await
            .respond(input.owner_generation, input.operation_id, input.response)
            .await;
        let (receipt, status) = match outcome {
            Ok(true) => (ClaudeOperationReceipt::Accepted, "accepted"),
            Ok(false) => (ClaudeOperationReceipt::Rejected, "rejected"),
            Err(_) => return Ok(result("unknown", false)),
        };
        finish_claude_receipt(
            self.receipts.clone(),
            owner.session_uuid,
            input.operation_id,
            "respond",
            fingerprint,
            receipt,
        )
        .await?;
        Ok(result(status, false))
    }
}
