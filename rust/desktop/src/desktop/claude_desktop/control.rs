use super::mailbox::Mailbox;
use anyhow::{Result, ensure};
use bridge_providers::claude_desktop::{Control, Library};
use bridge_storage::{ClaudeOperationReceipt as Receipt, CreationReservation, Journal};
use serde_json::Value;
use sha2::{Digest, Sha256};

/// Runs on the mailbox worker. Only an unambiguous reply may replace the
/// pre-dispatch unknown receipt. Neither request contents nor native IDs go to SQL.
pub(super) fn execute(
    library: &mut Library,
    slot: &mut Mailbox,
    receipts: &Journal,
    request: Control,
    verify: impl Fn() -> Result<()>,
) -> Result<Value> {
    let Some((kind, operation)) = request.operation() else {
        return library.control(slot, request, |_, _| anyhow::bail!("读取请求无法写入"));
    };
    let session = library.receipt_key(&request)?;
    let fingerprint = request.fingerprint()?;
    if matches!(kind, "create" | "fork") {
        let runtime = Sha256::digest(session.as_bytes()).into();
        match receipts.reserve_creation(operation, fingerprint, runtime)? {
            CreationReservation::Unknown => return Ok(request.result("unknown", true)),
            CreationReservation::Created { thread_id, .. } => {
                return Ok(request.creation_result(thread_id, true));
            }
            CreationReservation::Reserved => {}
        }
        let mut submitted = false;
        let result = library.create(slot, &request, |slot, change| {
            verify()?;
            submitted = true;
            slot.submit(change)
        });
        let child = match result {
            Err(reason) if !submitted => {
                receipts.release_pending(
                    operation,
                    fingerprint,
                    runtime,
                    &bridge_app::DispatchFailure::NotSent(anyhow::anyhow!(
                        "Claude Desktop 尚未提交创建"
                    )),
                )?;
                return Err(reason);
            }
            Ok(child) if verify().is_ok() => child,
            _ => return Ok(request.result("unknown", false)),
        };
        if receipts
            .record_created(operation, fingerprint, runtime, child)
            .is_err()
        {
            return Ok(request.result("unknown", false));
        }
        receipts.mark_complete(operation, fingerprint, runtime, child)?;
        return Ok(request.creation_result(child, false));
    }
    let proof = library.archive_proof(slot, &request)?;
    let reservation = if let Some(proof) = &proof {
        receipts.reserve_claude_archive(
            session,
            operation,
            fingerprint,
            proof.observed(),
            proof.target(),
            &proof.members()?,
        )?
    } else {
        receipts.reserve_claude_operation(session, operation, kind, fingerprint)?
    };
    match reservation {
        Receipt::Accepted => return Ok(request.result("accepted", true)),
        Receipt::Rejected => return Ok(request.result("rejected", true)),
        Receipt::Unknown => return Ok(request.result("unknown", true)),
        Receipt::Reserved => {}
    }
    let unknown = request.result("unknown", false);
    let mut submitted = false;
    let submit = |slot: &mut Mailbox, change| {
        verify()?;
        submitted = true;
        slot.submit(change)
    };
    let reply = match proof {
        Some(proof) => library.archive(slot, request, proof, submit),
        None => library.control(slot, request, submit),
    };
    if submitted && (reply.is_err() || verify().is_err()) {
        return Ok(unknown);
    }
    let outcome = match &reply {
        Err(_) => Receipt::Rejected,
        Ok(value) if value["status"] == "rejected" => Receipt::Rejected,
        Ok(value) => {
            ensure!(
                value["status"] == "confirmed" || value["status"] == "accepted",
                "Claude 操作结果待核对"
            );
            Receipt::Accepted
        }
    };
    if receipts
        .finish_claude_operation(session, operation, kind, fingerprint, outcome)
        .is_err()
    {
        return Ok(unknown);
    }
    reply
}
