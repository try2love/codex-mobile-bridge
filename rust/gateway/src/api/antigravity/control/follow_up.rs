//! Native callbacks are the only delivery trigger. Neither a GET nor an idle
//! status transition is permission to take queued text.
use super::*;
use bridge_providers::antigravity::{HookEvent, HookKind};
use bridge_storage::{AntigravityQueue, QueueChange, QueueMode};
use std::collections::HashMap;

mod approvals;
pub(crate) use approvals::hook_result;
pub(in crate::api) use approvals::{access_options, set_access};
pub(super) use approvals::{answer, approval_cards};

const HEARTBEAT: Duration = Duration::from_secs(300);

#[derive(Default)]
struct Activity {
    heartbeat: Option<(Uuid, [u8; 32], Instant)>,
    high_water: Option<u64>,
    stopped: bool,
    permissions: Option<approvals::Policy>,
}

impl Activity {
    fn live(&self, scope: &AntigravityQueue) -> bool {
        !self.stopped
            && self.heartbeat.is_some_and(|(id, turn, at)| {
                id == scope.binding && turn == scope.turn && at.elapsed() < HEARTBEAT
            })
    }

    fn record(&mut self, event: &HookEvent) -> Option<Value> {
        let initial = event.payload.initial_num_steps;
        if self.stopped {
            let next = event.kind == HookKind::PreInvocation
                && event.payload.invocation_num == Some(1)
                && initial
                    .zip(self.high_water)
                    .is_some_and(|(new, old)| new > old);
            if !next {
                if matches!(
                    event.kind,
                    HookKind::PreInvocation | HookKind::PostInvocation
                ) {
                    self.high_water = self.high_water.or(initial);
                }
                return Some(match event.kind {
                    HookKind::PreToolUse => json!({"decision":"deny","reason":"已停止当前操作"}),
                    HookKind::PreInvocation | HookKind::PostInvocation => {
                        json!({"terminationBehavior":"terminate"})
                    }
                    _ => json!({}),
                });
            }
            self.stopped = false;
        }
        if initial.is_some() && initial < self.high_water {
            return Some(fallback(event.kind));
        }
        self.high_water = self.high_water.max(initial);
        None
    }
}

fn fallback(kind: HookKind) -> Value {
    if kind == HookKind::PreToolUse {
        json!({"decision":"ask"})
    } else {
        json!({})
    }
}

#[derive(Default)]
pub(super) struct Hooks(tokio::sync::Mutex<HashMap<String, Activity>>);

impl Hooks {
    pub(super) async fn awaiting_tool(&self, session: &str) -> bool {
        self.0
            .lock()
            .await
            .get(session)
            .and_then(|activity| activity.permissions.as_ref())
            .is_some_and(approvals::Policy::waiting)
    }

    pub(super) async fn dispatch(
        &self,
        binding: &Binding,
        write: &writes::Guard<'_>,
        action: &Action,
        authorized: impl Fn() -> bool,
    ) -> bool {
        let mut sessions = self.0.lock().await;
        if matches!(action, Action::Send(_))
            && sessions
                .get(&binding.session)
                .and_then(|activity| activity.permissions.as_ref())
                .is_some_and(approvals::Policy::waiting)
        {
            return false;
        }
        if !authorized() || !write.dispatch() {
            return false;
        }
        match action {
            Action::Stop(_) => {
                let state = sessions.entry(binding.session.clone()).or_default();
                state.stopped = true;
                state.heartbeat = None;
                state.permissions = None;
            }
            Action::Send(_) => {
                if let Some(state) = sessions.get_mut(&binding.session) {
                    state.stopped = false;
                    state.heartbeat = None;
                    state.high_water = None;
                    if let Some(policy) = state.permissions.as_mut() {
                        policy.cancel_pending();
                    }
                }
            }
            _ => {}
        }
        true
    }
}

impl Controls {
    pub(super) async fn bind_hook(&self, binding: Binding) {
        let mut activities = self.hooks.0.lock().await;
        if let Some(activity) = activities.get_mut(&binding.session) {
            activity.permissions = None;
            activity.heartbeat = None;
        }
        self.insert(binding);
    }

    pub(crate) async fn reset_hooks(&self) {
        let mut activities = self.hooks.0.lock().await;
        for activity in activities.values_mut() {
            activity.permissions = None;
            activity.heartbeat = None;
        }
    }
    // Only the most recent explicit Continue owns the native hook. Other
    // logins cannot enqueue for it, even if they know the native UUID.
    fn hook_owner(&self, generation: Uuid, session: &str) -> Option<Arc<Binding>> {
        let sessions = self.sessions.lock().unwrap();
        sessions
            .iter()
            .rev()
            .find(|binding| {
                binding.generation == generation
                    && binding.session == session
                    && binding.created.elapsed() < Duration::from_secs(3600)
            })
            .cloned()
    }
}

impl Binding {
    fn owns_hook(&self, service: &Gateway) -> bool {
        service.antigravity.active(self.generation)
            && service.auth.active_owner(&self.login)
            && service
                .antigravity_controls
                .hook_owner(self.generation, &self.session)
                .is_some_and(|binding| binding.id == self.id)
    }

    fn queue(&self, turn: [u8; 32]) -> AntigravityQueue {
        AntigravityQueue {
            account: self.account.clone(),
            session: self.session.clone(),
            binding: self.id,
            turn,
        }
    }

    fn invalidate(&self, service: &Gateway) {
        if let Ok(id) = Uuid::parse_str(&self.session) {
            service.updates.invalidate_session(id);
        }
    }
}

pub(crate) async fn hook(service: &Gateway, event: HookEvent) -> Result<Value> {
    ensure!(service.local_management);
    let generation = service
        .antigravity
        .current()
        .context("未启用接入")?
        .generation;
    let evidence = event.clone();
    let session = service
        .antigravity
        .read(generation, move |store| {
            store.hook_session(&evidence).map_err(|_| Failure::Missing)
        })
        .await
        .map_err(|_| anyhow::anyhow!("Hook 来源无效"))?;
    let controls = &service.antigravity_controls;
    let binding = controls
        .hook_owner(generation, &session)
        .context("请先继续会话")?;
    ensure!(binding.owns_hook(service));
    let state = binding.fresh(service).await?;
    let _dispatch = controls.dispatch.read().await;
    let mut sessions = controls.hooks.0.lock().await;
    ensure!(binding.owns_hook(service));
    if controls.writes.stopping(&binding.session) {
        return Ok(match event.kind {
            HookKind::PreToolUse => json!({"decision":"deny"}),
            HookKind::PreInvocation | HookKind::PostInvocation => {
                json!({"terminationBehavior":"terminate"})
            }
            _ => json!({}),
        });
    }
    if sessions.len() >= 128 {
        sessions.retain(|id, _| controls.hook_owner(generation, id).is_some());
    }
    let activity = sessions.entry(session).or_default();
    if let Some(reply) = activity.record(&event) {
        return Ok(reply);
    }
    let Some(turn) = state.user_turn else {
        activity.heartbeat = None;
        return Ok(fallback(event.kind));
    };
    let scope = binding.queue(turn);
    let live = activity.live(&scope);
    if event.kind == HookKind::Stop {
        activity.heartbeat = None;
        let pending = activity
            .permissions
            .as_ref()
            .is_some_and(approvals::Policy::waiting);
        if let Some(policy) = activity.permissions.as_mut() {
            policy.cancel_pending();
        }
        binding.invalidate(service);
        if pending || !live || !event.normal_stop() || !state.can_send {
            return Ok(json!({}));
        }
    } else {
        if !state.active {
            return Ok(fallback(event.kind));
        }
        activity.heartbeat = Some((binding.id, turn, Instant::now()));
        if !live {
            binding.invalidate(service);
        }
        let policy = activity.policy(binding.id);
        if event.kind == HookKind::PreToolUse {
            let response = policy.request(&event, turn);
            if response.get("wait").is_some() {
                binding.invalidate(service);
            }
            return Ok(response);
        }
        if !live || event.kind != HookKind::PostInvocation {
            return Ok(fallback(event.kind));
        }
    }
    let steer = event.kind == HookKind::PostInvocation;
    let journal = service.receipts.clone();
    let texts = tokio::task::spawn_blocking(move || journal.take_antigravity_queue(&scope, steer))
        .await??;
    if texts.is_empty() {
        return Ok(json!({}));
    }
    binding.invalidate(service);
    ensure!(binding.owns_hook(service));
    let combined = texts.join("\n\n");
    if steer {
        Ok(
            json!({"injectSteps":[{"userMessage":combined}], "terminationBehavior":"force_continue"}),
        )
    } else {
        Ok(
            json!({"decision":"continue", "reason":format!("手机端发来新追问，请直接继续处理并回复用户：\n\n{combined}")}),
        )
    }
}

pub(super) async fn decorate(
    service: &Gateway,
    binding: &Binding,
    state: &Observation,
    meta: &mut Value,
) -> bool {
    if !binding.owns_hook(service) {
        return false;
    }
    let journal = service.receipts.clone();
    let account = binding.account.clone();
    let session = binding.session.clone();
    let Ok(Ok(rows)) =
        tokio::task::spawn_blocking(move || journal.antigravity_pending(&account, &session)).await
    else {
        return false;
    };
    if !binding.owns_hook(service) {
        return false;
    }
    meta["queuedCount"] = json!(rows.len());
    meta["queued"] = Value::Array(rows);
    let Some(turn) = state.user_turn else {
        return false;
    };
    state.active
        && binding.owns_hook(service)
        && service
            .antigravity_controls
            .hooks
            .0
            .lock()
            .await
            .get(&binding.session)
            .is_some_and(|activity| activity.live(&binding.queue(turn)))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(in crate::api) struct Edit {
    id: Uuid,
    session_id: String,
    queue_id: Uuid,
    operation: String,
}

pub(in crate::api) async fn queue_action(
    State(service): State<Shared>,
    headers: HeaderMap,
    RawQuery(query): RawQuery,
    Json(input): Json<Edit>,
) -> Response {
    let id = input.queue_id;
    let change = match input.operation.as_str() {
        "cancel" | "edit" => QueueChange::Remove {
            id,
            edit: input.operation == "edit",
        },
        "queue" => QueueChange::Switch {
            id,
            mode: QueueMode::Queue,
        },
        "steer" => QueueChange::Switch {
            id,
            mode: QueueMode::Steer,
        },
        _ => return error(StatusCode::BAD_REQUEST, "排队操作无效"),
    };
    change_queue(
        &service,
        headers,
        query,
        &input.session_id,
        input.id,
        change,
        None,
    )
    .await
}

pub(super) async fn enqueue(
    service: &Gateway,
    headers: HeaderMap,
    query: Option<String>,
    input: Message,
) -> Response {
    if needs_commands(&input.text, &input.plugins, input.work_mode) || input.text.len() > 32 * 1024
    {
        return error(
            StatusCode::BAD_REQUEST,
            "排队或插话仅支持 32 KiB 以内的普通文本",
        );
    }
    let mode = if input.mode == "steer" {
        QueueMode::Steer
    } else {
        QueueMode::Queue
    };
    let change = QueueChange::Enqueue {
        mode,
        text: input.text,
    };
    change_queue(
        service,
        headers,
        query,
        &input.session_id,
        input.id,
        change,
        Some((input.expected_turn_id, input.model_revision)),
    )
    .await
}

async fn change_queue(
    service: &Gateway,
    headers: HeaderMap,
    query: Option<String>,
    session: &str,
    id: Uuid,
    change: QueueChange,
    target: Option<(String, String)>,
) -> Response {
    let (generation, login) = match authorize(service, &headers, query, id, session) {
        Ok(value) => value,
        Err(response) => return response,
    };
    let controls = &service.antigravity_controls;
    let Some(binding) = controls.find(generation, &login, session) else {
        return disabled();
    };
    let Some(write) = controls.writes.begin(session, None) else {
        return conflict();
    };
    let Ok(state) = binding.fresh(service).await else {
        return conflict();
    };
    if let Some((expected, revision)) = target {
        let Ok(selected) = binding.selection(service).await else {
            return conflict();
        };
        if state.stop_id(binding.id) != expected || binding.model_revision(&selected) != revision {
            return conflict();
        }
    }
    let _dispatch = controls.dispatch.read().await;
    let hooks = controls.hooks.0.lock().await;
    let scope = binding.queue(state.user_turn.unwrap_or_default());
    if !matches!(change, QueueChange::Remove { .. })
        && (!state.active
            || state.user_turn.is_none()
            || !hooks
                .get(session)
                .is_some_and(|activity| activity.live(&scope)))
    {
        return conflict();
    }
    if !binding.owns_hook(service) || !write.dispatch() {
        return conflict();
    }
    let enqueue = if let QueueChange::Enqueue { mode, .. } = change {
        Some(mode)
    } else {
        None
    };
    let journal = service.receipts.clone();
    let result =
        tokio::task::spawn_blocking(move || journal.change_antigravity_queue(&scope, id, change))
            .await;
    binding.invalidate(service);
    match result {
        Ok(Ok(text)) if binding.owns_hook(service) => {
            if let Some(mode) = enqueue {
                return Json(
                    json!({"status":"queued","id":id,"delivery":format!("hook-{}",mode.name())}),
                )
                .into_response();
            }
            Json(json!({"status":"accepted","id":id,"text":text})).into_response()
        }
        Ok(Err(_)) => error(StatusCode::CONFLICT, "队列已变化或已满，请刷新聊天"),
        _ => unknown(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn antigravity_stopped_hooks_require_a_new_first_invocation_over_the_high_water_mark()
    -> Result<()> {
        let mut activity = Activity {
            stopped: true,
            high_water: Some(6),
            ..Default::default()
        };
        let mut event = HookEvent::parse(
            HookKind::PreToolUse,
            &serde_json::to_vec(&json!({
                "conversationId":Uuid::new_v4(),"rootConversationId":Uuid::new_v4(),
                "transcriptPath":"/example/transcript.jsonl", "hookEventName":"PreToolUse",
                "initialNumSteps":5,"invocationNum":1
            }))?,
        )?;
        assert_eq!(activity.record(&event).unwrap()["decision"], "deny");
        event.kind = HookKind::Stop;
        assert_eq!(activity.record(&event), Some(json!({})));
        event.kind = HookKind::PostInvocation;
        assert_eq!(
            activity.record(&event).unwrap()["terminationBehavior"],
            "terminate"
        );
        event.kind = HookKind::PreInvocation;
        for (number, steps) in [(1, None), (2, Some(7)), (1, Some(6))] {
            event.payload.initial_num_steps = steps;
            event.payload.invocation_num = Some(number);
            assert_eq!(
                activity.record(&event).unwrap()["terminationBehavior"],
                "terminate"
            );
        }
        event.payload.initial_num_steps = Some(7);
        assert!(activity.record(&event).is_none());
        assert!(!activity.stopped);
        Ok(())
    }
}
