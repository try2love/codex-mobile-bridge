//! Keep the tool waiter in the gateway. The CLI releases its private command
//! lock between short polls, including while the human is deciding.
use super::*;
use axum::extract::Query;
use serde::Serialize;

#[derive(Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
enum Mode {
    Desktop,
    MobileAsk,
    AutoAllow,
}

impl Mode {
    fn label(self) -> &'static str {
        match self {
            Self::Desktop => "电脑端处理",
            Self::MobileAsk => "手机端审批",
            Self::AutoAllow => "自动允许",
        }
    }
}

struct Waiting {
    turn: [u8; 32],
    card: Value,
    created: Instant,
    last_poll: Instant,
    decision: Option<bool>,
}

impl Waiting {
    fn valid(&self) -> bool {
        self.created.elapsed() < Duration::from_secs(280)
            && self.last_poll.elapsed() < Duration::from_secs(6)
    }
}

pub(super) struct Policy {
    owner: Uuid,
    revision: Uuid,
    mode: Mode,
    pending: HashMap<Uuid, Waiting>,
}

impl Activity {
    pub(super) fn policy(&mut self, owner: Uuid) -> &mut Policy {
        if self
            .permissions
            .as_ref()
            .is_some_and(|grant| grant.owner != owner)
        {
            self.permissions = None;
        }
        self.permissions.get_or_insert_with(|| Policy {
            owner,
            revision: Uuid::new_v4(),
            mode: Mode::Desktop,
            pending: HashMap::new(),
        })
    }
}

impl Policy {
    pub(super) fn cancel_pending(&mut self) {
        self.pending.clear();
        self.revision = Uuid::new_v4();
    }

    pub(super) fn waiting(&self) -> bool {
        self.pending.values().any(Waiting::valid)
    }

    fn options(&self) -> Value {
        json!({"status":"accepted","accessRevision":self.revision,"mode":self.mode,"options":[
            {"value":"desktop","label":Mode::Desktop.label()},
            {"value":"mobile-ask","label":Mode::MobileAsk.label()},
            {"value":"auto-allow","label":Mode::AutoAllow.label(),"requiresConfirmation":true}
        ]})
    }

    pub(super) fn request(&mut self, event: &HookEvent, turn: [u8; 32]) -> Value {
        let Some(tool) = event.tool.as_ref() else {
            return json!({"decision":"ask"});
        };
        match self.mode {
            Mode::Desktop => return json!({"decision":"ask"}),
            Mode::AutoAllow => return json!({"decision":"allow"}),
            Mode::MobileAsk => {}
        }
        self.pending
            .retain(|_, item| item.valid() && item.turn == turn);
        if self.pending.len() >= 8 {
            return json!({"decision":"ask"});
        }
        let ticket = Uuid::new_v4();
        let card = json!({"id":format!("agy-perm-{ticket}"),"tool":tool.name,"input":tool.input,
            "needsInput":false,"decisions":[{"id":"accept","label":"允许本次"},{"id":"decline","label":"拒绝"}]});
        let created = Instant::now();
        self.pending.insert(
            ticket,
            Waiting {
                turn,
                card,
                created,
                last_poll: created,
                decision: None,
            },
        );
        json!({"wait":ticket})
    }
}

pub(in crate::api::antigravity::control) async fn approval_cards(
    service: &Gateway,
    binding: &Binding,
    turn: Option<[u8; 32]>,
    meta: &mut Value,
) -> Vec<Value> {
    let sessions = service.antigravity_controls.hooks.0.lock().await;
    let Some(policy) = sessions
        .get(&binding.session)
        .and_then(|activity| activity.permissions.as_ref())
        .filter(|policy| policy.owner == binding.id && binding.owns_hook(service))
    else {
        return vec![];
    };
    meta["capabilities"]["permissions"] = json!(true);
    meta["permissionMode"] = json!(policy.mode);
    meta["permissionLabel"] = json!(policy.mode.label());
    let mut cards: Vec<_> = policy
        .pending
        .values()
        .filter(|item| item.valid() && item.decision.is_none() && Some(item.turn) == turn)
        .collect();
    cards.sort_by_key(|item| item.created);
    cards.into_iter().map(|item| item.card.clone()).collect()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(in crate::api) struct AccessQuery {
    session_id: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(in crate::api) struct Access {
    id: Uuid,
    session_id: String,
    access_revision: Uuid,
    mode: Mode,
    #[serde(default)]
    confirmed: bool,
}

pub(in crate::api) async fn access_options(
    State(service): State<Shared>,
    headers: HeaderMap,
    Query(input): Query<AccessQuery>,
) -> Response {
    let Some(entry) = service
        .antigravity
        .current()
        .filter(|_| service.local_management && valid_id(&input.session_id))
    else {
        return disabled();
    };
    let Some(login) = service.auth.session_owner(&headers) else {
        return disabled();
    };
    let controls = &service.antigravity_controls;
    let Some(binding) = controls.find(entry.generation, &login, &input.session_id) else {
        return disabled();
    };
    let sessions = controls.hooks.0.lock().await;
    let Some(policy) = sessions
        .get(&input.session_id)
        .and_then(|state| state.permissions.as_ref())
        .filter(|policy| policy.owner == binding.id && binding.owns_hook(&service))
    else {
        return conflict();
    };
    Json(policy.options()).into_response()
}

pub(in crate::api) async fn set_access(
    State(service): State<Shared>,
    headers: HeaderMap,
    RawQuery(query): RawQuery,
    Json(input): Json<Access>,
) -> Response {
    let session = &input.session_id;
    let (generation, login) = match authorize(&service, &headers, query, input.id, session) {
        Ok(value) => value,
        Err(response) => return response,
    };
    if (input.mode == Mode::AutoAllow) != input.confirmed {
        return error(StatusCode::BAD_REQUEST, "请确认当前聊天的审批方式");
    }
    let controls = &service.antigravity_controls;
    let Some(binding) = controls.find(generation, &login, session) else {
        return disabled();
    };
    let Some(write) = controls.writes.begin(session, None) else {
        return conflict();
    };
    if binding.fresh(&service).await.is_err() {
        return conflict();
    }
    let _dispatch = controls.dispatch.read().await;
    let mut sessions = controls.hooks.0.lock().await;
    let Some(policy) = sessions
        .get_mut(session)
        .and_then(|state| state.permissions.as_mut())
    else {
        return conflict();
    };
    if policy.owner != binding.id
        || policy.revision != input.access_revision
        || !binding.owns_hook(&service)
        || !write.dispatch()
    {
        return conflict();
    }
    policy.cancel_pending();
    policy.mode = input.mode;
    binding.invalidate(&service);
    Json(policy.options()).into_response()
}

pub(in crate::api::antigravity::control) async fn answer(
    service: &Gateway,
    binding: &Binding,
    state: &Observation,
    ticket: Uuid,
    input: &Reply,
    write: writes::Guard<'_>,
) -> Response {
    if !matches!(input.decision.as_str(), "accept" | "decline") || !input.answers.is_null() {
        return error(StatusCode::BAD_REQUEST, "审批选项无效");
    }
    let mut sessions = service.antigravity_controls.hooks.0.lock().await;
    let Some(item) = sessions
        .get_mut(&binding.session)
        .and_then(|activity| activity.permissions.as_mut())
        .filter(|policy| policy.owner == binding.id)
        .and_then(|policy| policy.pending.get_mut(&ticket))
    else {
        return conflict();
    };
    if !item.valid()
        || item.decision.is_some()
        || !state.active
        || state.user_turn != Some(item.turn)
        || !binding.owns_hook(service)
        || !write.dispatch()
    {
        return conflict();
    }
    item.decision = Some(input.decision == "accept");
    binding.invalidate(service);
    Json(json!({"status":"accepted","id":input.id})).into_response()
}

pub(crate) async fn hook_result(service: &Gateway, ticket: Uuid) -> Result<Value> {
    let controls = &service.antigravity_controls;
    let deny = || json!({"decision":"deny"});
    let Some(generation) = service
        .antigravity
        .current()
        .filter(|_| service.local_management)
        .map(|e| e.generation)
    else {
        return Ok(deny());
    };
    let (binding, turn, revision) = {
        let mut sessions = controls.hooks.0.lock().await;
        let Some((session, policy)) = sessions
            .iter_mut()
            .filter_map(|(session, activity)| Some((session, activity.permissions.as_mut()?)))
            .find(|(_, policy)| policy.pending.contains_key(&ticket))
        else {
            return Ok(deny());
        };
        let Some(binding) = controls
            .hook_owner(generation, session)
            .filter(|binding| binding.id == policy.owner && binding.owns_hook(service))
        else {
            policy.pending.remove(&ticket);
            return Ok(deny());
        };
        let item = policy.pending.get_mut(&ticket).unwrap();
        if item.valid() && item.decision.is_none() {
            item.last_poll = Instant::now();
            return Ok(json!({"wait":ticket}));
        }
        let item = policy.pending.remove(&ticket).unwrap();
        binding.invalidate(service);
        if !item.valid() || item.decision != Some(true) {
            return Ok(deny());
        }
        (binding, item.turn, policy.revision)
    };
    // Recheck after the user answered. A stop, mode switch or reconnect can
    // still cancel a decision until the hook receives its single reply.
    let state = binding.fresh(service).await?;
    let _dispatch = controls.dispatch.read().await;
    let sessions = controls.hooks.0.lock().await;
    let same = sessions
        .get(&binding.session)
        .and_then(|activity| activity.permissions.as_ref())
        .is_some_and(|policy| {
            policy.owner == binding.id
                && policy.mode == Mode::MobileAsk
                && policy.revision == revision
        });
    if !same
        || !binding.owns_hook(service)
        || controls.writes.stopping(&binding.session)
        || !state.active
        || state.user_turn != Some(turn)
    {
        return Ok(deny());
    }
    Ok(json!({"decision":"allow"}))
}
