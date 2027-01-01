use super::{Shared, changed, disabled, error, observe, revision, valid_id};
use crate::api::deepseek::creation::{accepted, record_created, unknown};
use axum::{
    Json,
    extract::{RawQuery, State},
    http::{HeaderMap, StatusCode},
    response::Response,
};
use bridge_app::DispatchFailure;
use bridge_storage::CreationReservation;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::time::Instant;
use tokio::task::spawn_blocking;
use uuid::Uuid;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Request {
    id: Uuid,
    session_id: String,
    expected_state: String,
    message_id: String,
}

pub(super) async fn create(
    State(service): State<Shared>,
    headers: HeaderMap,
    RawQuery(query): RawQuery,
    Json(request): Json<Request>,
) -> Response {
    if query.is_some()
        || request.id.is_nil()
        || !valid_id(&request.session_id)
        || request.expected_state.len() != 64
        || request.message_id.len() > 81
    {
        return error(StatusCode::BAD_REQUEST, "Harness 分支请求无效");
    }
    let Some(login) = service
        .auth
        .session_owner(&headers)
        .filter(|_| service.local_management)
    else {
        return disabled();
    };
    let Some(entry) = service.deepseek.current() else {
        return disabled();
    };
    let Ok(slot) = service.creation_slots.clone().try_acquire_owned() else {
        return changed();
    };
    // Cancellation by the browser must not release the reservation in flight.
    let id = request.id;
    tokio::spawn(async move {
        let _slot = slot;
        let controls = &service.deepseek_controls;
        let Ok(_dispatch) = controls.dispatch.try_lock() else {
            return changed();
        };
        let session = &request.session_id;
        let generation = entry.generation;
        let Some(binding) = controls.attached(&login, generation, session) else {
            return changed();
        };
        let _selection = controls.selection.read().await;
        let started = Instant::now();
        let Ok((plugin, state)) = service
            .deepseek
            .read_waiting(generation, observe(session))
            .await
        else {
            return changed();
        };
        let authorized = || {
            service.auth.active_owner(&login)
                && service.deepseek.active(generation)
                && controls.binding(&login, generation, session, &state, started) == Some(binding)
        };
        if !authorized()
            || request.expected_state != revision(&login, generation, Some(binding), &state)
        {
            return changed();
        }
        let Ok(fork) = state.fork(&plugin, generation, &request.message_id) else {
            return changed();
        };
        let intent = Sha256::digest(request.expected_state.as_bytes()).into();
        let target = fork.target;
        let receipts = service.receipts.clone();
        let reserved = spawn_blocking(move || receipts.reserve_fork(id, intent, target)).await;
        if !authorized() && !matches!(reserved, Ok(Ok(CreationReservation::Reserved))) {
            return disabled();
        }
        match reserved {
            Ok(Ok(CreationReservation::Reserved)) => {}
            Ok(Ok(CreationReservation::Created { thread_id, .. })) => {
                return accepted(id, thread_id, true);
            }
            Ok(Ok(CreationReservation::Unknown)) => return unknown(id, true),
            _ => return changed(),
        }
        match fork.dispatch(authorized).await {
            Ok(Some(child)) => {
                let reply = record_created(&service, id, intent, target, child).await;
                if authorized() { reply } else { disabled() }
            }
            Ok(None) => {
                let receipts = service.receipts.clone();
                let released = spawn_blocking(move || {
                    receipts.release_pending(
                        id,
                        intent,
                        target,
                        &DispatchFailure::NotSent(anyhow::anyhow!("Harness 会话已变化")),
                    )
                })
                .await;
                if matches!(released, Ok(Ok(()))) {
                    changed()
                } else {
                    unknown(id, false)
                }
            }
            Err(_) => unknown(id, false),
        }
    })
    .await
    .unwrap_or_else(|_| unknown(id, false))
}
