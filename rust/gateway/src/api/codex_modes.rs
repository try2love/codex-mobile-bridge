use super::{Options, Shared, codex_enabled, error};
use axum::{
    Json,
    extract::{Path, Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use bridge_app::{LiveSession, submit};
use bridge_codex::live::modes::WorkModes;
use bridge_domain::{
    Delivery, Operation,
    codex_modes::{ExpectedGoal, GoalChange, GoalStatus, valid_objective},
};
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

pub(super) fn decorate(state: &mut Value, modes: WorkModes, idle: bool) {
    state["access"]["canUseModes"] = json!(modes.plan || modes.goal_available);
    state["access"]["canUseGoal"] = json!(modes.goal_available);
    state["capabilities"]["plan"] = json!(modes.plan);
    state["capabilities"]["goal"] = json!(modes.goal_available);
    state["collaborationMode"] = json!(modes.collaboration_mode);
    state["goalRuntimeAvailable"] = json!(modes.goal_available);
    let status = modes.goal.as_ref().map(|goal| goal.status);
    state["capabilities"]["goalPause"] = json!(status.is_some_and(GoalStatus::can_pause));
    state["capabilities"]["goalResume"] = json!(idle && status.is_some_and(GoalStatus::can_resume));
    state["goal"] = json!(modes.goal);
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Control {
    id: Uuid,
    expected: ExpectedGoal,
    status: Option<GoalStatus>,
    objective: Option<String>,
    ui_locale: Option<String>,
}

pub(super) async fn control(
    State(service): State<Shared>,
    Path((thread, action)): Path<(Uuid, String)>,
    Query(options): Query<Options>,
    Json(input): Json<Control>,
) -> Response {
    if !options.local()
        || input.id.is_nil()
        || thread.is_nil()
        || input.ui_locale.is_some_and(|locale| locale.len() > 32)
        || !valid_objective(&input.expected.objective)
        || input.expected.created_at <= 0
    {
        return error(StatusCode::BAD_REQUEST, "目标请求无效");
    }
    let expected = input.expected;
    let change = match (action.as_str(), input.status, input.objective) {
        ("cancel", None, None) => GoalChange::Cancel { expected },
        ("status", Some(GoalStatus::Paused), None) => GoalChange::Pause { expected },
        ("status", Some(GoalStatus::Active), None) => GoalChange::Resume { expected },
        ("edit", None, Some(objective)) if valid_objective(&objective) => GoalChange::Edit {
            expected,
            objective,
        },
        _ => return error(StatusCode::BAD_REQUEST, "目标操作无效"),
    };
    apply(service, thread, input.id, change).await
}

pub(super) async fn create(service: Shared, thread: Uuid, id: Uuid, objective: String) -> Response {
    apply(service, thread, id, GoalChange::Create { objective }).await
}

async fn apply(service: Shared, thread: Uuid, id: Uuid, change: GoalChange) -> Response {
    if !codex_enabled(&service) {
        return error(StatusCode::FORBIDDEN, "当前 Codex 入口未启用");
    }
    let Some(live) = service.live_sessions.read().await.get(&thread).cloned() else {
        return error(StatusCode::CONFLICT, "请先明确恢复此 Codex 会话");
    };
    let Ok(owner) = live.owner().await else {
        return error(StatusCode::CONFLICT, "Codex 会话归属已变化");
    };
    if owner.thread.thread_id != thread {
        return error(StatusCode::CONFLICT, "Codex 会话归属不匹配");
    }
    let operation = Operation::Goal {
        change: change.clone(),
    };
    let delivery = submit(
        live.as_ref(),
        service.receipts.as_ref(),
        &owner,
        id,
        operation,
    )
    .await;
    service.updates.invalidate_session(thread);
    match delivery {
        Ok(Delivery::Accepted) if matches!(change, GoalChange::Create { .. }) => {
            Json(json!({"status":"accepted", "activation":{"status":"accepted"}})).into_response()
        }
        Ok(Delivery::Accepted) => {
            // A receipt can outlive the goal it modified. Never put stale goal
            // data back into the composer on a duplicate request.
            if let Ok(modes) = live.work_modes().await
                && modes.goal_available
                && change.confirmed(modes.goal.as_ref().map(|goal| goal.identity()).as_ref())
            {
                return Json(json!({"confirmed":true,"result":{"goal":modes.goal}}))
                    .into_response();
            }
            error(StatusCode::CONFLICT, "目标状态已变化，请刷新后核对")
        }
        Ok(Delivery::Rejected) => (
            StatusCode::BAD_REQUEST,
            Json(json!({
                "code":"send_not_submitted", "error":"目标或会话状态已变化，请刷新后重试"
            })),
        )
            .into_response(),
        Ok(Delivery::Unknown) => {
            Json(json!({"status":"unknown", "confirmed":false})).into_response()
        }
        Err(_) => error(StatusCode::CONFLICT, "请检查目标状态和请求标识"),
    }
}
