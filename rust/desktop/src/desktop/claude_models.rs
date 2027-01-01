use super::{
    ClaudeLiveOwner, Console, claude_operation_fingerprint, claude_owner_response,
    finish_claude_receipt, reserve_claude_receipt,
};
use anyhow::{Context, Result, ensure};
use bridge_app::normalization::validate_claude_creation_model;
use bridge_domain::CreationSelection;
use bridge_providers::ClaudeSessionModels;
use bridge_storage::ClaudeOperationReceipt as Receipt;
use serde::Deserialize;
use serde_json::Value;
use uuid::Uuid;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Settings {
    id: String,
    owner_generation: Uuid,
    operation_id: Uuid,
    selection: CreationSelection,
}

pub(super) fn identity(owner: &ClaudeLiveOwner, source: &ClaudeSessionModels) -> Result<String> {
    source.identity(
        owner.session_uuid,
        &owner.profile_identity,
        &owner.session_guard,
    )
}

impl Console {
    pub(super) async fn claude_session_settings(&self, value: Value) -> Result<Value> {
        let input: Settings = serde_json::from_value(value).context("Claude 模型设置请求无效")?;
        let operation = input.operation_id;
        ensure!(!operation.is_nil(), "Claude 操作标识无效");
        let intent = serde_json::to_string(&input.selection)?;
        ensure!(intent.len() <= 2048, "Claude 模型设置请求过长");
        let _write = self.acquire_write_gate().await;
        let owner = self
            .claude_live_owner(&input.id, input.owner_generation)
            .await?;
        let session = owner.session_uuid;
        let fingerprint = claude_operation_fingerprint(
            session,
            Some(input.owner_generation),
            "settings",
            Some(&owner.profile_identity),
            Some(&owner.session_guard),
            Some(&intent),
        )?;
        let result = |status, replayed| {
            claude_owner_response(session, input.owner_generation, operation, status, replayed)
        };
        match reserve_claude_receipt(
            self.receipts.clone(),
            session,
            operation,
            "settings",
            fingerprint,
        )
        .await?
        {
            Receipt::Accepted => return Ok(result("accepted", true)),
            Receipt::Rejected => return Ok(result("rejected", true)),
            Receipt::Unknown => return Ok(result("unknown", false)),
            Receipt::Reserved => {}
        }
        let runtime = owner.runtime.lock().await;
        let source = runtime.session_models(Uuid::new_v4()).await;
        let (receipt, status) = match source {
            Ok(source)
                if validate_claude_creation_model(
                    &input.selection,
                    identity(&owner, &source)?,
                    Some(source.catalog.clone()),
                )
                .is_ok() =>
            {
                if runtime
                    .change_model(operation, &source, &input.selection)
                    .await
                    .is_err()
                {
                    return Ok(result("unknown", false));
                }
                (Receipt::Accepted, "accepted")
            }
            _ => (Receipt::Rejected, "rejected"),
        };
        finish_claude_receipt(
            self.receipts.clone(),
            session,
            operation,
            "settings",
            fingerprint,
            receipt,
        )
        .await?;
        Ok(result(status, false))
    }
}
