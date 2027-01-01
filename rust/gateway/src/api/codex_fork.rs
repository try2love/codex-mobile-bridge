use super::{Shared, error, history_sync, pins::Provider};
use axum::{
    Json,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::Response,
};
use bridge_app::{DispatchFailure, LiveSession};
use bridge_codex::live::fork::ForkPoint;
use bridge_domain::{CodexOwnerIdentity, Source};
use bridge_storage::CreationReservation;
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::time::Duration;
use tokio::task::spawn_blocking;
use uuid::Uuid;

const MAX_EDIT_CHARS: usize = 100_000;
// JSON.stringify can expand a control character to six bytes. Reserve space
// for the workbench request metadata without raising the global body limit.
pub(super) const MAX_REQUEST_BYTES: usize = MAX_EDIT_CHARS * 6 + 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Local {
    host: Option<String>,
    entry: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Request {
    id: Uuid,
    action: String,
    key: String,
    version: String,
    text: Value,
}

fn changed() -> Response {
    error(
        StatusCode::CONFLICT,
        "请重新接入原会话并选择已完成的原消息或最终回复",
    )
}

fn unknown(source: Uuid, target: Uuid) -> Json<Value> {
    Json(json!({"status":"unknown", "host":"local","id":target,"source":{"id":source}}))
}

pub(super) async fn create(
    State(service): State<Shared>,
    Path(thread): Path<Uuid>,
    Query(local): Query<Local>,
    headers: HeaderMap,
    Json(mut input): Json<Request>,
) -> Result<Json<Value>, Response> {
    if !crate::workspace::local_access(&service) {
        return Err(error(StatusCode::FORBIDDEN, "该入口未开启本机消息操作"));
    }
    let Some(key) = input.key.strip_prefix("sync.") else {
        return Err(changed());
    };
    let valid_action = match input.action.as_str() {
        "fork" => input.text.is_null(),
        "edit" | "edit-fork" => input
            .text
            .as_str()
            .is_some_and(|text| !text.trim().is_empty() && text.chars().count() <= MAX_EDIT_CHARS),
        _ => false,
    };
    if !matches!(local.host.as_deref(), None | Some("local"))
        || !matches!(local.entry.as_deref(), None | Some("desktop"))
        || thread.is_nil()
        || input.id.is_nil()
        || !valid_action
        || !key.strip_suffix("-0").is_some_and(valid_hash)
        || !valid_hash(&input.version)
    {
        return Err(error(StatusCode::BAD_REQUEST, "消息操作请求无效"));
    }
    input.key = key.to_owned();
    let login = service.auth.session_owner(&headers).ok_or_else(changed)?;
    // A disconnected Web client must not cancel native confirmation or the receipt.
    tokio::spawn(apply(service, headers, login, thread, input))
        .await
        .unwrap_or_else(|_| Ok(unknown(thread, thread)))
}

fn valid_hash(value: &str) -> bool {
    value.len() == 24 && value.bytes().all(|c| c.is_ascii_hexdigit())
}

async fn apply(
    service: Shared,
    headers: HeaderMap,
    login: String,
    thread: Uuid,
    request: Request,
) -> Result<Json<Value>, Response> {
    let Request {
        id,
        key,
        version,
        action,
        text,
    } = request;
    let _slot = service
        .creation_slots
        .try_acquire()
        .map_err(|_| changed())?;
    let live = service
        .live_sessions
        .read()
        .await
        .get(&thread)
        .cloned()
        .ok_or_else(changed)?;
    let binding = service
        .codex_predictions
        .binding(&login, &live)
        .ok_or_else(changed)?;
    let authorized = || {
        !service.shutdown.is_cancelled()
            && service.auth.active_owner(&login)
            && crate::workspace::local_access(&service)
            && service.codex_predictions.binding(&login, &live).as_ref() == Some(&binding)
    };
    let owner = live.owner().await.map_err(|_| changed())?;
    if !authorized()
        || owner.thread.thread_id != thread
        || !crate::workspace::available(&service, owner.thread.source)
    {
        return Err(changed());
    }
    let intent = if action == "fork" {
        serde_json::to_vec(&("codex/fork", &login, &owner, &binding, &key, &version))
    } else {
        serde_json::to_vec(&(
            "codex/edit",
            &action,
            &login,
            &owner,
            &binding,
            &key,
            &version,
            &text,
        ))
    }
    .map_err(|_| changed())?;
    let intent = Sha256::digest(intent).into();
    if action == "edit" {
        let receipts = service.receipts.clone();
        let prior = spawn_blocking(move || receipts.prior_edit(id, intent))
            .await
            .map_err(|_| changed())?
            .map_err(|_| changed())?;
        if let Some(prior) = prior {
            if !authorized()
                || !live
                    .joined_account()
                    .await
                    .is_ok_and(|account| account == binding.1)
            {
                return Err(changed());
            }
            return Ok(match prior {
                CreationReservation::Created {
                    thread_id,
                    complete: true,
                } if thread_id == thread => Json(
                    json!({"status":"accepted","host":"local","id":thread,"source":{"id":thread},"draft":null}),
                ),
                _ => unknown(thread, thread),
            });
        }
    }
    let point = tokio::time::timeout(
        Duration::from_secs(30),
        history_sync::fork_point(&service, &owner.thread, &key, &version),
    )
    .await
    .map_err(|_| changed())??;
    if point.is_input() != text.is_string() {
        return Err(changed());
    }
    // A new proxy, login, or browser UUID cannot replay an unresolved cut.
    let cut = Sha256::digest(
        serde_json::to_vec(&(
            if point.is_input() {
                "codex/edit"
            } else {
                "codex/fork"
            },
            &owner.runtime.codex_home,
            thread,
            point.turn(),
        ))
        .map_err(|_| changed())?,
    )
    .into();
    let resume = service.resume_lock.lock().await;
    if !service
        .live_sessions
        .read()
        .await
        .get(&thread)
        .is_some_and(|current| std::sync::Arc::ptr_eq(&live, current))
        || !authorized()
        || !live
            .joined_account()
            .await
            .is_ok_and(|account| account == binding.1)
    {
        return Err(changed());
    }
    let receipts = service.receipts.clone();
    let reservation = spawn_blocking(move || receipts.reserve_fork(id, intent, cut)).await;
    let child = match reservation {
        Ok(Ok(CreationReservation::Created {
            thread_id,
            complete,
        })) => {
            if !complete && point.is_input() {
                return Ok(unknown(thread, thread_id));
            }
            thread_id
        }
        Ok(Ok(CreationReservation::Unknown)) => return Ok(unknown(thread, thread)),
        Ok(Ok(CreationReservation::Reserved)) => {
            let receipts = service.receipts.clone();
            let result = if action == "edit" {
                live.edit_last_input(
                    &owner,
                    &binding.1,
                    &point,
                    id,
                    text.as_str().unwrap(),
                    authorized,
                )
                .await
                .map(|()| thread)
            } else {
                live.fork_turn(&owner, &binding.1, &point, authorized).await
            };
            drop(resume);
            match result {
                Ok(child) => {
                    let mut draft = false;
                    if action == "edit-fork" {
                        let edit = BranchEdit {
                            service: &service,
                            source: &owner,
                            login: &login,
                            account: &binding.1,
                            point: &point,
                            id,
                            text: text.as_str().unwrap(),
                        };
                        match edit.apply(child, headers, authorized).await {
                            Ok(()) => (),
                            Err(DispatchFailure::NotSent(_)) => draft = true,
                            Err(DispatchFailure::Unknown(_)) => {
                                service.updates.invalidate_session(child);
                                service.updates.list_changed(Provider::Codex);
                                return Ok(unknown(thread, child));
                            }
                        }
                    }
                    let saved = spawn_blocking(move || {
                        receipts.record_created(id, intent, cut, child)?;
                        if !draft {
                            receipts.mark_complete(id, intent, cut, child)?;
                        }
                        Ok::<(), anyhow::Error>(())
                    })
                    .await;
                    service.updates.list_changed(Provider::Codex);
                    service.updates.invalidate_session(child);
                    if !matches!(saved, Ok(Ok(()))) {
                        return Ok(unknown(thread, child));
                    }
                    if draft && authorized() {
                        return Ok(Json(json!({"status":"created","host":"local","id":child,
                            "source":{"id":thread,"turnId":point.turn()},"draft":text})));
                    }
                    child
                }
                Err(failure @ DispatchFailure::NotSent(_)) => {
                    let released =
                        spawn_blocking(move || receipts.release_pending(id, intent, cut, &failure))
                            .await;
                    if !matches!(released, Ok(Ok(()))) {
                        return Ok(unknown(thread, thread));
                    }
                    return Err(changed());
                }
                Err(DispatchFailure::Unknown(_)) => {
                    service.updates.list_changed(Provider::Codex);
                    service.updates.invalidate_session(thread);
                    return Ok(unknown(thread, thread));
                }
            }
        }
        _ => return Err(changed()),
    };
    if !authorized() {
        return Err(changed());
    }
    Ok(Json(json!({"status":"accepted","host":"local","id":child,
        "source":{"id":thread,"turnId":point.turn()},"draft":null})))
}

struct BranchEdit<'a> {
    service: &'a Shared,
    source: &'a CodexOwnerIdentity,
    login: &'a str,
    account: &'a str,
    point: &'a ForkPoint,
    id: Uuid,
    text: &'a str,
}

impl BranchEdit<'_> {
    // The user's edit-fork action authorizes this one child. Attach it through
    // the normal resume and approval path before writing to its own proxy.
    async fn apply(
        &self,
        child: Uuid,
        headers: HeaderMap,
        authorized: impl Fn() -> bool,
    ) -> Result<(), DispatchFailure> {
        let unavailable = || DispatchFailure::NotSent(anyhow::anyhow!("无法核验新分支"));
        if !authorized()
            || self.service.auth.session_owner(&headers).as_deref() != Some(self.login)
            || !super::connect_local_codex(self.service.clone(), child, headers)
                .await
                .status()
                .is_success()
        {
            return Err(unavailable());
        }
        let _resume = self.service.resume_lock.lock().await;
        let live = self
            .service
            .live_sessions
            .read()
            .await
            .get(&child)
            .cloned()
            .ok_or_else(unavailable)?;
        let owner = live.owner().await.map_err(DispatchFailure::NotSent)?;
        let binding = self
            .service
            .codex_predictions
            .binding(self.login, &live)
            .ok_or_else(unavailable)?;
        if owner.runtime != self.source.runtime
            || owner.thread.thread_id != child
            || owner.thread.source != Source::Cli
            || owner.thread.cwd != self.source.thread.cwd
            || owner.thread.provider != self.source.thread.provider
            || binding.1 != self.account
        {
            return Err(unavailable());
        }
        live.edit_last_input(&owner, self.account, self.point, self.id, self.text, || {
            authorized()
                && self
                    .service
                    .codex_predictions
                    .binding(self.login, &live)
                    .as_ref()
                    == Some(&binding)
        })
        .await
    }
}
