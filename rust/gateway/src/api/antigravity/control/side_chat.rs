//! Side questions are independent conversations. Their native identities never
//! come from Web requests, even when the App has not indexed their transcript.
use super::*;
use axum::extract::Query;
use bridge_storage::CreationReservation;
use tokio::task::spawn_blocking;

impl Controls {
    pub(in crate::api) fn side(
        &self,
        generation: Uuid,
        login: &str,
        session: &str,
    ) -> Option<SideChat> {
        let sessions = self.sessions.lock().unwrap();
        let mut matched = None;
        for binding in sessions.iter().filter(|b| {
            b.generation == generation
                && b.login == login
                && b.created.elapsed() < Duration::from_secs(3600)
        }) {
            if let Some(side) = binding
                .sides
                .lock()
                .unwrap()
                .iter()
                .find(|s| s.id() == session)
            {
                if matched.is_some() {
                    return None;
                }
                matched = Some(side.clone());
            }
        }
        matched
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(in crate::api) struct Directory {
    session_id: String,
    entry: Option<String>,
}

pub(in crate::api) async fn list(
    State(service): State<Shared>,
    headers: HeaderMap,
    Query(input): Query<Directory>,
) -> Response {
    if !valid_id(&input.session_id) || input.entry.is_some_and(|e| !e.is_empty()) {
        return error(StatusCode::BAD_REQUEST, "Antigravity 侧聊目录无效");
    }
    let Some(login) = service
        .auth
        .session_owner(&headers)
        .filter(|_| service.local_management)
    else {
        return disabled();
    };
    let Some(entry) = service.antigravity.current() else {
        return disabled();
    };
    let Some(binding) =
        service
            .antigravity_controls
            .find(entry.generation, &login, &input.session_id)
    else {
        return disabled();
    };
    let Ok(state) = binding.fresh(&service).await else {
        return conflict();
    };
    let Some(sides) = state.side_chats else {
        return conflict();
    };
    if !service.auth.active_owner(&login) || binding.project.is_none() || !binding.current(&service)
    {
        return disabled();
    }
    Json(json!({"chats":sides.iter().map(SideChat::entry).collect::<Vec<_>>()})).into_response()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(in crate::api) struct Question {
    id: Uuid,
    session_id: String,
    text: String,
    expected_state: String,
}

pub(in crate::api) async fn create(
    State(service): State<Shared>,
    headers: HeaderMap,
    RawQuery(query): RawQuery,
    Json(input): Json<Question>,
) -> Response {
    let (generation, login) =
        match authorize(&service, &headers, query, input.id, &input.session_id) {
            Ok(scope) => scope,
            Err(reason) => return reason,
        };
    if input.text.trim().is_empty()
        || input.text.chars().count() > 100_000
        || input.text.contains('\0')
        || input.expected_state.len() != 64
    {
        return error(StatusCode::BAD_REQUEST, "侧边问题或会话版本无效");
    }
    let Some(binding) = service
        .antigravity_controls
        .find(generation, &login, &input.session_id)
    else {
        return disabled();
    };
    tokio::spawn(submit(service, binding, input))
        .await
        .unwrap_or_else(|_| unknown())
}

async fn submit(service: Shared, binding: Arc<Binding>, input: Question) -> Response {
    let controls = &service.antigravity_controls;
    let Some(write) = controls.writes.begin(&binding.session, None) else {
        return conflict();
    };
    let _dispatch = controls.dispatch.read().await;
    let authorized = || {
        service.auth.active_owner(&binding.login)
            && binding.current(&service)
            && !service.shutdown.is_cancelled()
            && !write.cancelled()
    };
    let Some(project) = &binding.project else {
        return conflict();
    };
    let Ok(selection) = binding.selection(&service).await else {
        return conflict();
    };
    let revision = binding.model_revision(&selection);
    let ready = |state: &Observation| {
        state.side_chats.is_some() && state.side_chat_target(&revision) == input.expected_state
    };
    let Ok(state) = binding.fresh(&service).await else {
        return conflict();
    };
    if !authorized() || !ready(&state) {
        return conflict();
    }
    if let Some(model) = &selection
        && !binding
            .native
            .resolve_model(&binding.account, &model.model, &model.effort)
            .await
            .is_ok_and(|m| m == *model)
    {
        return conflict();
    }
    let id = input.id;
    let text = input.text.trim();
    let intent =
        Sha256::digest(serde_json::to_vec(&(&binding.login, &input.expected_state, text)).unwrap())
            .into();
    let target = Sha256::digest(
        serde_json::to_vec(&(
            "antigravity/side-question",
            &binding.session,
            &binding.account,
            project,
            text,
        ))
        .unwrap(),
    )
    .into();
    let receipts = service.receipts.clone();
    let accepted = |child: Uuid| {
        Json(json!({"status":"accepted","id":id,"sessionId":child,"host":"local"})).into_response()
    };
    match spawn_blocking(move || receipts.reserve_fork(id, intent, target)).await {
        Ok(Ok(CreationReservation::Reserved)) => {}
        Ok(Ok(CreationReservation::Unknown)) => return unknown(),
        Ok(Ok(CreationReservation::Created {
            thread_id,
            complete: true,
        })) if authorized()
            && state
                .side_chats
                .as_ref()
                .is_some_and(|sides| sides.iter().any(|s| s.id() == thread_id.to_string())) =>
        {
            return accepted(thread_id);
        }
        _ => return conflict(),
    }
    if !binding
        .fresh(&service)
        .await
        .is_ok_and(|current| ready(&current))
        || !binding
            .selection(&service)
            .await
            .is_ok_and(|s| s == selection)
        || !authorized()
        || !write.dispatch()
    {
        let receipts = service.receipts.clone();
        let failure = bridge_app::DispatchFailure::NotSent(anyhow::anyhow!("主聊天或授权已变化"));
        return match spawn_blocking(move || receipts.release_pending(id, intent, target, &failure))
            .await
        {
            Ok(Ok(())) => conflict(),
            _ => unknown(),
        };
    }
    // A StartCascade timeout may already have created a new conversation.
    // Keep the reservation across both RPCs, including lost first-message ACKs.
    let Ok(question) = binding.native.start_side_question().await else {
        return unknown();
    };
    if !binding
        .fresh(&service)
        .await
        .is_ok_and(|current| ready(&current))
        || !binding
            .selection(&service)
            .await
            .is_ok_and(|s| s == selection)
        || !authorized()
        || binding
            .native
            .send_side_question(&question, text, selection.as_ref())
            .await
            .is_err()
    {
        return unknown();
    }
    let child = question.id();
    // The App adds its annotation after the first message, not at StartCascade.
    for delay in [0, 100, 300] {
        if delay > 0 {
            tokio::time::sleep(Duration::from_millis(delay)).await;
        }
        let Ok(latest) = binding.fresh(&service).await else {
            return unknown();
        };
        if !authorized() || !ready(&latest) {
            return unknown();
        }
        if latest
            .side_chats
            .as_ref()
            .is_some_and(|sides| sides.iter().any(|s| s.id() == child.to_string()))
        {
            let journal = service.receipts.clone();
            let saved = spawn_blocking(move || {
                journal.record_created(id, intent, target, child)?;
                journal.mark_complete(id, intent, target, child)
            })
            .await;
            return if matches!(saved, Ok(Ok(()))) && authorized() {
                accepted(child)
            } else {
                unknown()
            };
        }
    }
    unknown()
}
