//! Reuse a live CLI's already generated draft. The history and update paths
//! carry only an opaque reference, never the text or a sampling request.
use super::*;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Request {
    session_id: String,
    source_turn_id: String,
    prediction_id: String,
    generate: bool,
}

pub(super) struct Draft {
    turn: String,
    token: String,
    text: String,
}

impl Draft {
    pub(super) fn hint(&self) -> Value {
        json!({"sourceTurnId":self.turn,"id":self.token,"status":"ready","source":"claude-code"})
    }
}

pub(super) async fn current(
    service: &Gateway,
    login: &str,
    id: &str,
    view: &View,
) -> Option<Draft> {
    let live = view.owner.as_ref()?;
    let operation = live.last_send?;
    if view.status != Some(Status::Idle) {
        return None;
    }
    let candidate = tokio::time::timeout(
        Duration::from_secs(2),
        live.runtime.prompt_suggestion(operation),
    )
    .await
    .ok()??;
    // A different CLI may have appended a new turn to the same JSONL file.
    // A saved page by itself cannot establish that this live draft still fits.
    let store = service.claude.clone();
    let session = id.to_owned();
    let detail = tokio::task::spawn_blocking(move || store.saved_history(&session, None, 1))
        .await
        .ok()?
        .ok()?;
    let answer = detail.messages.last()?;
    if detail.session_guard != view.snapshot.guard()
        || detail.session.archived
        || detail.session.archive_incomplete
        || answer.role != "assistant"
        || answer.event_id != candidate.reply.to_string()
        || !allowed(service, login)
    {
        return None;
    }
    let sessions = service.claude_controls.sessions.read().await;
    let current = sessions.get(&live.runtime.session_id())?;
    if current.login != login
        || current.last_send != Some(operation)
        || !Arc::ptr_eq(&current.runtime, &live.runtime)
        || current.runtime.status() != Status::Idle
    {
        return None;
    }
    let source = digest((&view.revision, &detail.session_guard, candidate.reply));
    Some(Draft {
        turn: hex::encode(&source[..16]),
        token: hex::encode(&candidate.id.as_bytes()[..12]),
        text: candidate.text,
    })
}

pub(super) async fn read(
    State(service): State<Shared>,
    RawQuery(query): RawQuery,
    headers: HeaderMap,
    Json(request): Json<Request>,
) -> Response {
    let Some(login) = service.auth.session_owner(&headers) else {
        return error(StatusCode::UNAUTHORIZED, "请登录");
    };
    if !allowed(&service, &login) || request.generate {
        return error(
            StatusCode::FORBIDDEN,
            "仅支持读取当前 Claude 进程已有的输入建议",
        );
    }
    let Some(native) = service.claude.session_uuid(&request.session_id) else {
        return error(StatusCode::FORBIDDEN, "仅支持当前本机 Claude CLI 会话");
    };
    if query.is_some() || request.source_turn_id.len() != 32 || request.prediction_id.len() != 24 {
        return error(StatusCode::BAD_REQUEST, "输入建议请求无效");
    }
    let stale = || error(StatusCode::CONFLICT, "账号或会话已变化，请重新打开建议设置");
    let Some(view) = view(&service, &login, &request.session_id, native).await else {
        return stale();
    };
    let Some(draft) = current(&service, &login, &request.session_id, &view).await else {
        return stale();
    };
    if draft.turn != request.source_turn_id
        || draft.token != request.prediction_id
        || service.auth.session_owner(&headers).as_ref() != Some(&login)
    {
        return stale();
    }
    Json(json!({"text":draft.text})).into_response()
}
