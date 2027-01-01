use super::{HostedIdentity, MAX_CONTROL_REQUESTS};
use crate::app_server::{AppServerError, current_server_version, matches_server_process};
use crate::live::{
    APPROVAL_METHODS, ApprovalItemKey, StartedItems, approval_notice_key,
    matches_approval_item_read, notification_id, track_started_item, valid_organization_id,
};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Weak},
};
use uuid::Uuid;

pub(super) type ServerRequests = HashMap<String, ServerRequest>;

// Revoking Bridge access must not consume the original App's right to answer.
pub(super) struct ServerRequest {
    pub(super) value: Value,
    approval: Option<Arc<Approval>>,
}

struct Approval {
    key: ApprovalItemKey,
    changes: Option<Value>,
}

impl ServerRequest {
    pub(super) fn new(value: Value, started: Option<&mut StartedItems>) -> Self {
        let approval = approval_target(&value).map(|(thread, turn, item)| {
            let key = (thread, turn.to_owned(), item.to_owned());
            let changes = if value["method"] == "item/fileChange/requestApproval" {
                started
                    .and_then(|items| items.remove(&key))
                    .flatten()
                    .and_then(|mut context| context.as_object_mut()?.remove("changes"))
            } else {
                None
            };
            Arc::new(Approval { key, changes })
        });
        Self { value, approval }
    }

    pub(super) fn target(&self) -> Option<(Uuid, &str)> {
        let (thread, turn, _) = &self.approval.as_ref()?.key;
        Some((*thread, turn))
    }
}

impl Approval {
    fn finish_item_read(&self, value: &mut Value) {
        let Some(changes) = &self.changes else { return };
        // An in-progress fileChange has no row until the native App resolves it.
        // Only fill an exact empty page, never replace native data or an error.
        if value.get("error").is_none() && value["result"] == json!({"data":[]}) {
            value["result"]["data"] = json!([{"turnId":self.key.1,"item":{
                "id":self.key.2,"type":"fileChange","status":"inProgress","changes":changes
            }}]);
        }
    }
}

fn allows_read(method: &str, params: &Value) -> bool {
    let Some(fields) = params.as_object() else {
        return false;
    };
    match method {
        "thread/read" => {
            fields.len() == 2
                && params["includeTurns"] == false
                && params["threadId"]
                    .as_str()
                    .is_some_and(|id| !id.trim().is_empty())
        }
        "account/read" => *params == json!({"refreshToken":false}),
        "account/rateLimits/read" => *params == crate::identity::quota_read_params(),
        "project/list" | "threadSection/list" => {
            fields.len() == 2
                && params["limit"] == 100
                && fields.get("cursor").is_some_and(|cursor| {
                    cursor.is_null()
                        || cursor
                            .as_str()
                            .is_some_and(crate::live::valid_organization_cursor)
                })
        }
        "skills/list" => {
            fields.len() == 2
                && params["forceReload"] == false
                && matches!(params["cwds"].as_array().map(Vec::as_slice), Some([Value::String(cwd)]) if !cwd.is_empty())
        }
        "server/diagnostics"
        | "config/read"
        | "model/list"
        | "thread/list"
        | "thread/loaded/list"
        | "thread/turns/list"
        | "thread/items/list"
        | "thread/backgroundTerminals/list"
        | "thread/goal/get" => true,
        _ => false,
    }
}

pub(super) const WRITE_METHODS: &[&str] = &[
    "thread/start",
    "thread/fork",
    "thread/inject_items",
    "thread/name/set",
    "thread/delete",
    "thread/archive",
    "thread/unarchive",
    "thread/metadata/update",
    "thread/section/move",
    "turn/start",
    "turn/steer",
    "turn/interrupt",
    "thread/settings/update",
    "thread/compact/start",
    "thread/revert",
    "thread/sample",
];

fn allows_write(method: &str, params: &Value) -> bool {
    let Some(fields) = params.as_object() else {
        return false;
    };
    if !WRITE_METHODS.contains(&method) {
        return false;
    }
    // The local UI can change a project's assignment, never arbitrary Git
    // metadata, section ordering, or the contents of the project catalog.
    let valid_thread = || {
        params["threadId"].as_str().is_some_and(|id| {
            Uuid::parse_str(id).is_ok_and(|thread| !thread.is_nil() && thread.to_string() == id)
        })
    };
    match method {
        "thread/archive" | "thread/unarchive" => fields.len() == 1 && valid_thread(),
        "thread/metadata/update" => {
            fields.len() == 2
                && valid_thread()
                && params["projectId"]
                    .as_str()
                    .is_some_and(|id| id.is_empty() || valid_organization_id(Some(id)))
        }
        "thread/section/move" => {
            fields.len() == 2
                && valid_thread()
                && fields.get("sectionId").is_some_and(|section| {
                    section.is_null()
                        || section
                            .as_str()
                            .is_some_and(|id| valid_organization_id(Some(id)))
                })
        }
        _ => true,
    }
}

pub(super) enum Action {
    Native(Value),
    App(Value),
    Reply(u64, Result<Value, AppServerError>),
    Event(Value),
    Identity(Option<HostedIdentity>),
    Invalidate,
}
enum Pending {
    App {
        id: Value,
        initialize: bool,
        epoch: Uuid,
    },
    Bridge {
        ticket: u64,
        // The router owns the only strong reference. Reusing an ID after
        // resolution must not authorize an earlier, still in-flight read.
        approval: Option<Weak<Approval>>,
    },
    Probe {
        epoch: Uuid,
        version: String,
        server_info: Value,
    },
}

pub(super) fn approval_target(request: &Value) -> Option<(Uuid, &str, &str)> {
    if !APPROVAL_METHODS.contains(&request["method"].as_str()?) {
        return None;
    }
    let params = &request["params"];
    let raw_thread = params["threadId"].as_str()?;
    let thread = Uuid::parse_str(raw_thread).ok()?;
    notification_id(thread, request)?;
    let turn = params["turnId"].as_str()?;
    let item = params["itemId"].as_str()?;
    (thread.to_string() == raw_thread).then_some((thread, turn, item))
}

// Apply the same native lifetime to the reconnect snapshot and each admitted
// connection. The original App also owns requests outside the approval allowlist.
pub(super) fn retire_requests(
    requests: &mut ServerRequests,
    notice: &Value,
    started: Option<&mut StartedItems>,
) {
    let params = &notice["params"];
    let Some(thread) = params["threadId"].as_str().filter(|id| !id.is_empty()) else {
        return;
    };
    match notice["method"].as_str() {
        Some("serverRequest/resolved") => {
            if let Some(key) = id_key(&params["requestId"])
                && requests
                    .get(&key)
                    .is_some_and(|r| r.value["params"]["threadId"] == thread)
            {
                requests.remove(&key);
            }
        }
        Some("item/started" | "item/completed" | "item/fileChange/patchUpdated") => {
            let Some(key) = approval_notice_key(notice) else {
                return;
            };
            let mut invalidated = false;
            for request in requests.values_mut() {
                if request
                    .approval
                    .as_ref()
                    .is_some_and(|approval| approval.key == key)
                    && matches!(
                        request.value["method"].as_str(),
                        Some(
                            "item/fileChange/requestApproval"
                                | "item/commandExecution/requestApproval"
                        )
                    )
                {
                    request.approval = None;
                    invalidated = true;
                }
            }
            if let Some(items) = started {
                track_started_item(items, key, notice, invalidated);
            }
        }
        Some("turn/completed") => {
            if let Some(turn) = params["turn"]["id"].as_str().filter(|id| !id.is_empty()) {
                requests.retain(|_, request| {
                    request.value["params"]["threadId"] != thread
                        || request.value["params"]["turnId"] != turn
                });
                if let (Some(items), Ok(owner)) = (started, Uuid::parse_str(thread)) {
                    items.retain(|(id, t, _), _| *id != owner || t != turn);
                }
            }
        }
        Some("thread/status/changed") if params["status"]["type"] != "notLoaded" => {}
        Some("thread/closed" | "thread/reverted" | "thread/status/changed") => {
            requests.retain(|_, request| {
                request.value["params"]["threadId"] != thread
                    || approval_target(&request.value).is_none()
            });
            if let (Some(items), Ok(owner)) = (started, Uuid::parse_str(thread)) {
                items.retain(|(id, _, _), _| *id != owner);
            }
        }
        _ => {}
    }
}

pub(super) struct Router {
    home: PathBuf,
    native_pid: u32,
    execution: bool,
    prefix: String,
    sequence: u64,
    epoch: Uuid,
    identity: Option<HostedIdentity>,
    pending: HashMap<String, Pending>,
    server_requests: ServerRequests,
    started_items: StartedItems,
}
impl Router {
    pub(super) fn new(home: PathBuf, native_pid: u32, execution: bool) -> Self {
        Self {
            home,
            native_pid,
            execution,
            prefix: format!("cmb-hosted-{}:", Uuid::new_v4()),
            sequence: 0,
            epoch: Uuid::new_v4(),
            identity: None,
            pending: HashMap::new(),
            server_requests: HashMap::new(),
            started_items: HashMap::new(),
        }
    }
    fn identifier(&mut self) -> Result<(u64, String), AppServerError> {
        self.sequence = self
            .sequence
            .checked_add(1)
            .ok_or_else(|| not_sent("原生请求编号已耗尽"))?;
        Ok((self.sequence, format!("{}{}", self.prefix, self.sequence)))
    }
    pub(super) fn route_app(&mut self, mut value: Value) -> Result<Vec<Action>, AppServerError> {
        let mut actions = Vec::new();
        if value.get("method").is_some() && value.get("id").is_some() {
            let original = value["id"].clone();
            id_key(&original).ok_or_else(|| protocol("App 请求编号无效"))?;
            let initialize = value["method"] == "initialize";
            if initialize {
                self.epoch = Uuid::new_v4();
                self.identity = None;
                self.server_requests.clear();
                self.started_items.clear();
                self.pending
                    .retain(|_, pending| matches!(pending, Pending::App { .. }));
                actions.push(Action::Identity(None));
                actions.push(Action::Invalidate);
            }
            let (_, id) = self.identifier()?;
            self.pending.insert(
                id.clone(),
                Pending::App {
                    id: original,
                    initialize,
                    epoch: self.epoch,
                },
            );
            value["id"] = json!(id);
        } else if value.get("method").is_none() && value.get("id").is_some() {
            let key = id_key(&value["id"]).ok_or_else(|| protocol("App 响应编号无效"))?;
            // A Bridge answer, resolution or previous App answer consumed it.
            if self.server_requests.remove(&key).is_none() {
                return Ok(actions);
            }
        }
        actions.push(Action::Native(value));
        Ok(actions)
    }
    pub(super) fn route_native(&mut self, mut value: Value) -> Result<Vec<Action>, AppServerError> {
        if value.get("method").is_some() || value.get("id").is_none() {
            if value["method"].is_string() {
                if let Some(id) = value.get("id") {
                    let key = id_key(id).ok_or_else(|| protocol("原生请求编号无效"))?;
                    let started = (self.execution
                        && self.server_requests.len() < MAX_CONTROL_REQUESTS)
                        .then_some(&mut self.started_items);
                    self.server_requests
                        .insert(key, ServerRequest::new(value.clone(), started));
                } else {
                    retire_requests(
                        &mut self.server_requests,
                        &value,
                        self.execution.then_some(&mut self.started_items),
                    );
                }
            }
            return Ok(vec![Action::Event(value.clone()), Action::App(value)]);
        }
        let Some(id) = value["id"].as_str() else {
            return Ok(Vec::new());
        };
        let Some(pending) = self.pending.remove(id) else {
            return Ok(Vec::new());
        };
        if value.get("result").is_none() && value.get("error").is_none() {
            return Err(protocol("原生响应缺少结果"));
        }
        match pending {
            Pending::Bridge { ticket, approval } => {
                if let Some(request) = approval {
                    let Some(approval) = request.upgrade() else {
                        return Ok(vec![Action::Reply(
                            ticket,
                            Err(protocol("原生审批已结束，条目读取已失效")),
                        )]);
                    };
                    approval.finish_item_read(&mut value);
                }
                Ok(vec![Action::Reply(ticket, Ok(value))])
            }
            Pending::Probe {
                epoch,
                version,
                server_info,
            } => {
                if epoch != self.epoch || !matches_server_process(&value["result"], self.native_pid)
                {
                    return Ok(Vec::new());
                }
                let identity = HostedIdentity {
                    generation: epoch,
                    native_pid: self.native_pid,
                    home: self.home.clone(),
                    version,
                    server_info,
                };
                self.identity = Some(identity.clone());
                Ok(vec![Action::Identity(Some(identity))])
            }
            Pending::App {
                id,
                initialize,
                epoch,
            } => {
                value["id"] = id;
                let mut actions = vec![Action::App(value.clone())];
                if initialize && epoch == self.epoch {
                    let info = &value["result"];
                    if let Some(version) = current_server_version(info)
                        && same_home(&self.home, &info["codexHome"])
                        && self.native_pid != 0
                    {
                        let (_, id) = self.identifier()?;
                        self.pending.insert(
                            id.clone(),
                            Pending::Probe {
                                epoch: self.epoch,
                                version: version.to_owned(),
                                server_info: info.clone(),
                            },
                        );
                        actions.push(Action::Native(
                            json!({"id":id,"method":"server/diagnostics","params":{}}),
                        ));
                    }
                }
                Ok(actions)
            }
        }
    }
    fn check(&self, expected: Uuid) -> Result<(), AppServerError> {
        if self
            .identity
            .as_ref()
            .is_some_and(|identity| identity.generation == expected)
        {
            Ok(())
        } else {
            Err(not_sent("Hosted Desktop 的当前执行者尚未核验或已变化"))
        }
    }
    pub(super) fn pending_requests(&self, expected: Uuid) -> Result<Vec<Value>, AppServerError> {
        self.check(expected)?;
        let values = self
            .server_requests
            .values()
            .filter(|request| request.approval.is_some())
            .map(|request| request.value.clone())
            .collect::<Vec<_>>();
        if values.len() > MAX_CONTROL_REQUESTS {
            return Err(not_sent("原生待处理审批超过控制连接容量"));
        }
        Ok(values)
    }
    fn approval_for_read(&self, query: &Value) -> Result<Weak<Approval>, AppServerError> {
        let mut matches = self.server_requests.values().filter_map(|request| {
            let approval = request.approval.as_ref()?;
            let (thread, turn, _) = &approval.key;
            matches_approval_item_read(&request.value, *thread, turn, query).then_some(approval)
        });
        let Some(request) = matches.next() else {
            return Err(not_sent("找不到匹配的原生待处理审批"));
        };
        if matches.next().is_some() {
            return Err(not_sent("原生条目对应多项待处理审批"));
        }
        Ok(Arc::downgrade(request))
    }

    pub(super) fn request(
        &mut self,
        expected: Uuid,
        method: &str,
        params: Value,
        execution: bool,
    ) -> Result<(u64, Value), AppServerError> {
        self.check(expected)?;
        let approval = match method {
            "thread/items/read" if self.execution && !execution => {
                Some(self.approval_for_read(&params)?)
            }
            _ if !execution && allows_read(method, &params) => None,
            _ if execution && self.execution && allows_write(method, &params) => None,
            _ => return Err(not_sent("此原生请求未在当前 Hosted 权限范围内")),
        };
        if self
            .pending
            .values()
            .filter(|pending| matches!(pending, Pending::Bridge { .. }))
            .count()
            >= MAX_CONTROL_REQUESTS
        {
            return Err(not_sent("Hosted Desktop 请求队列已满"));
        }
        let (ticket, id) = self.identifier()?;
        let value = json!({"id":id,"method":method,"params":params});
        if serde_json::to_vec(&value)
            .map_err(|_| not_sent("原生请求格式无效"))?
            .len()
            > 16 * 1024 * 1024
        {
            return Err(not_sent("原生请求超过大小限制"));
        }
        self.pending
            .insert(id, Pending::Bridge { ticket, approval });
        Ok((ticket, value))
    }
    pub(super) fn respond(
        &mut self,
        expected: Uuid,
        id: Value,
        thread: Uuid,
        turn: &str,
        result: Value,
    ) -> Result<Value, AppServerError> {
        self.check(expected)?;
        let key = id_key(&id).ok_or_else(|| not_sent("原生审批编号无效"))?;
        let request = self
            .server_requests
            .get(&key)
            .ok_or_else(|| not_sent("原生审批已处理"))?;
        if !self.execution || request.target() != Some((thread, turn)) || !result.is_object() {
            return Err(not_sent("原生审批不属于当前授权回合"));
        }
        let value = json!({"id":id,"result":result});
        if serde_json::to_vec(&value)
            .map_err(|_| not_sent("原生审批格式无效"))?
            .len()
            > 16 * 1024 * 1024
        {
            return Err(not_sent("原生审批超过大小限制"));
        }
        self.server_requests.remove(&key);
        Ok(value)
    }
    pub(super) fn abandon(&mut self, ticket: u64) {
        self.pending.retain(
            |_, pending| !matches!(pending, Pending::Bridge { ticket: id, .. } if *id == ticket),
        );
    }
}
fn same_home(home: &Path, value: &Value) -> bool {
    if !home.is_absolute() {
        return false;
    }
    let Some(path) = value
        .as_str()
        .map(Path::new)
        .filter(|path| path.is_absolute())
    else {
        return false;
    };
    match (home.canonicalize(), path.canonicalize()) {
        (Ok(expected), Ok(actual)) => expected == actual,
        _ => false,
    }
}
pub(super) fn id_key(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(format!("s:{text}")),
        Value::Number(number) if number.is_i64() || number.is_u64() => Some(format!("n:{number}")),
        _ => None,
    }
}
fn not_sent(message: &str) -> AppServerError {
    AppServerError::NotSent(message.into())
}
fn protocol(message: &str) -> AppServerError {
    AppServerError::Protocol(message.into())
}
