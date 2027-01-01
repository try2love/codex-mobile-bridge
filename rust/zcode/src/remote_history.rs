use crate::rpc_codec::{MAX_SAFE_REQUEST_ID, RpcValue, to_json_value};
use crate::snapshot::{map_turn_state, turn_key};
use crate::{RelayRpcError, VerifiedAgentRelay, VerifiedRelayOwner};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet, VecDeque};
use std::fmt;
use std::path::Path;
use tokio::sync::{mpsc, oneshot};
use uuid::Uuid;

pub const REMOTE_HISTORY_PAGE_LIMIT: u64 = 40;
const MAX_IDENTIFIER_BYTES: usize = 128;
const MAX_TEXT_BYTES: usize = 1_048_576;
const MAX_PAGE_TEXT_BYTES: usize = 8 * 1_048_576;
const MAX_OPEN_CURSORS: usize = 64;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RemoteHistoryError {
    Rpc(RelayRpcError),
    RelayChanged,
    InvalidCursor,
    InvalidProjectTree,
    InvalidIdentifier,
    SessionNotFound,
    InvalidHistoryPage,
    HistoryChanged,
    PageTooLarge,
}

impl fmt::Display for RemoteHistoryError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Rpc(error) => return error.fmt(formatter),
            Self::RelayChanged => "ZCode 远控连接已变化，请刷新列表",
            Self::InvalidCursor => "ZCode 远控历史游标无效，请重新加载会话",
            Self::InvalidProjectTree => "ZCode 远控项目目录响应无效",
            Self::InvalidIdentifier => "ZCode 远控项目或会话标识无效",
            Self::SessionNotFound => "找不到此 ZCode 远控会话，请刷新列表",
            Self::InvalidHistoryPage => "ZCode 远控历史响应无效",
            Self::HistoryChanged => "ZCode 远控历史已变化，请重新加载会话",
            Self::PageTooLarge => "ZCode 远控历史页面超过安全上限",
        })
    }
}
impl std::error::Error for RemoteHistoryError {}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteProject {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteSession {
    pub id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    pub updated_at: i64,
    pub archived: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteSessionsSnapshot {
    pub relay_generation: Uuid,
    pub projects: Vec<RemoteProject>,
    pub sessions: Vec<RemoteSession>,
    pub connected: bool,
    pub read_only: bool,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RemoteHistoryOptions {
    pub relay_generation: Uuid,
    #[serde(default)]
    pub project_id: Option<String>,
    pub session_id: String,
    #[serde(default)]
    pub before_row_id: Option<u64>,
    #[serde(default)]
    pub revision: Option<u64>,
    #[serde(default)]
    pub log_epoch: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteHistoryMessage {
    pub id: String,
    pub role: String,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timestamp: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_started_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_completed_at: Option<u64>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteHistoryCursor {
    pub relay_generation: Uuid,
    pub has_more: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before_row_id: Option<u64>,
    pub revision: u64,
    pub log_epoch: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteHistoryPage {
    pub session_id: String,
    pub project_id: Option<String>,
    pub messages: Vec<RemoteHistoryMessage>,
    pub history: RemoteHistoryCursor,
    pub read_only: bool,
    pub notice: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProjectTree {
    projects: Vec<ProjectRow>,
    tasks: Vec<TaskRow>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProjectRow {
    id: String,
    host_id: String,
    name: String,
    deleted: bool,
    roots: Vec<ProjectRoot>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProjectRoot {
    root_path: String,
    is_primary: bool,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TaskRow {
    task_id: String,
    #[serde(default)]
    project_id: Option<String>,
    host_id: String,
    provider: Option<String>,
    #[serde(default)]
    workspace_path: Option<String>,
    #[serde(default)]
    workspace_identity: Option<String>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    updated_at: Option<i64>,
    archived: bool,
    #[serde(default)]
    deleted: bool,
    #[serde(default)]
    model: Option<String>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RowsRange {
    rows: Vec<Value>,
    at_seq: u64,
    at_revision: u64,
    at_log_epoch: String,
    has_more: bool,
}

impl RemoteHistoryOptions {
    pub fn validate(&self) -> Result<(), RemoteHistoryError> {
        if !valid_identifier(&self.session_id)
            || self
                .project_id
                .as_deref()
                .is_some_and(|id| !valid_identifier(id))
        {
            return Err(RemoteHistoryError::InvalidIdentifier);
        }
        match (self.before_row_id, self.revision, self.log_epoch.as_deref()) {
            (None, None, None) => Ok(()),
            (Some(before), Some(revision), Some(epoch))
                if before <= MAX_SAFE_REQUEST_ID
                    && revision <= MAX_SAFE_REQUEST_ID
                    && valid_identifier(epoch) =>
            {
                Ok(())
            }
            _ => Err(RemoteHistoryError::InvalidCursor),
        }
    }
}

pub(crate) struct RemoteHistoryReader {
    workspace: String,
    generation: Uuid,
    cursors: VecDeque<RemoteHistoryOptions>,
}

impl RemoteHistoryReader {
    pub(crate) fn new(workspace: &str) -> Self {
        Self {
            workspace: workspace.to_owned(),
            generation: Uuid::new_v4(),
            cursors: VecDeque::new(),
        }
    }

    fn snapshot(&self, value: Value) -> Result<RemoteSessionsSnapshot, RemoteHistoryError> {
        let tree: ProjectTree =
            serde_json::from_value(value).map_err(|_| RemoteHistoryError::InvalidProjectTree)?;
        if !is_absolute_workspace(&self.workspace) {
            return Err(RemoteHistoryError::InvalidProjectTree);
        }
        let mut projects = Vec::new();
        let mut seen = HashSet::new();
        let mut project_ids = HashSet::new();
        for project in tree.projects {
            if project.host_id != "local" || project.deleted {
                continue;
            }
            if !valid_identifier(&project.id) || !seen.insert(project.id.clone()) {
                return Err(RemoteHistoryError::InvalidProjectTree);
            }
            let mut roots = project.roots.iter().filter(|root| root.is_primary);
            let Some(root) = roots.next() else { continue };
            if roots.next().is_some() || !same_workspace(&root.root_path, &self.workspace) {
                continue;
            }
            project_ids.insert(project.id.clone());
            projects.push(RemoteProject {
                id: project.id,
                name: project.name,
            });
        }

        let mut sessions = Vec::new();
        let mut session_ids = HashSet::new();
        for task in tree.tasks {
            if task.deleted
                || task.host_id != "local"
                || task.provider.as_deref() != Some("glm")
                || task.workspace_identity.is_some()
                || !task
                    .workspace_path
                    .as_deref()
                    .is_some_and(|path| same_workspace(path, &self.workspace))
                || !valid_identifier(&task.task_id)
            {
                continue;
            }
            if !session_ids.insert(task.task_id.clone()) {
                return Err(RemoteHistoryError::InvalidProjectTree);
            }
            if task
                .project_id
                .as_ref()
                .is_some_and(|id| !project_ids.contains(id))
            {
                continue;
            }
            sessions.push(RemoteSession {
                id: task.task_id,
                title: task.title.unwrap_or_default(),
                project_id: task.project_id,
                updated_at: task.updated_at.unwrap_or_default(),
                archived: task.archived,
                model: task.model,
            });
        }
        sessions.sort_by(|first, second| {
            second
                .updated_at
                .cmp(&first.updated_at)
                .then_with(|| first.id.cmp(&second.id))
        });
        Ok(RemoteSessionsSnapshot {
            relay_generation: self.generation,
            projects,
            sessions,
            connected: true,
            read_only: true,
        })
    }

    fn check_request(&self, options: &RemoteHistoryOptions) -> Result<(), RemoteHistoryError> {
        options.validate()?;
        if options.relay_generation != self.generation {
            return Err(RemoteHistoryError::RelayChanged);
        }
        if options.before_row_id.is_some() && !self.cursors.contains(options) {
            return Err(RemoteHistoryError::InvalidCursor);
        }
        Ok(())
    }

    fn remember(&mut self, page: &RemoteHistoryPage) {
        self.cursors
            .retain(|cursor| cursor.session_id != page.session_id);
        if page.history.has_more {
            if self.cursors.len() == MAX_OPEN_CURSORS {
                self.cursors.pop_front();
            }
            self.cursors.push_back(RemoteHistoryOptions {
                relay_generation: self.generation,
                project_id: page.project_id.clone(),
                session_id: page.session_id.clone(),
                before_row_id: page.history.before_row_id,
                revision: Some(page.history.revision),
                log_epoch: Some(page.history.log_epoch.clone()),
            });
        }
    }
}

type Reply<T> = oneshot::Sender<Result<T, RemoteHistoryError>>;

enum Read {
    Browse(Reply<RemoteSessionsSnapshot>),
    History(RemoteHistoryOptions, Reply<RemoteHistoryPage>),
}

/// The desktop owns this handle. The single reader owns the socket, RPC
/// sequence and history cursors until the handle or the connection closes.
pub struct MonitoredRelay {
    owner: VerifiedRelayOwner,
    generation: Uuid,
    reads: mpsc::Sender<Read>,
}

impl MonitoredRelay {
    pub fn owner(&self) -> &VerifiedRelayOwner {
        &self.owner
    }

    pub fn relay_generation(&self) -> Uuid {
        self.generation
    }

    pub fn is_closed(&self) -> bool {
        self.reads.is_closed()
    }

    async fn request<T>(
        &self,
        read: impl FnOnce(Reply<T>) -> Read,
    ) -> Result<T, RemoteHistoryError> {
        let (reply, response) = oneshot::channel();
        self.reads
            .send(read(reply))
            .await
            .map_err(|_| RemoteHistoryError::RelayChanged)?;
        response
            .await
            .map_err(|_| RemoteHistoryError::RelayChanged)?
    }

    pub async fn browse(&self) -> Result<RemoteSessionsSnapshot, RemoteHistoryError> {
        self.request(Read::Browse).await
    }

    pub async fn history_page(
        &self,
        options: RemoteHistoryOptions,
    ) -> Result<RemoteHistoryPage, RemoteHistoryError> {
        self.request(|reply| Read::History(options, reply)).await
    }
}

impl VerifiedAgentRelay {
    pub fn monitor(mut self) -> (MonitoredRelay, impl Future<Output = RelayRpcError> + Send) {
        let (reads, mut commands) = mpsc::channel(1);
        let handle = MonitoredRelay {
            owner: self.owner().clone(),
            generation: self.relay_generation(),
            reads,
        };
        let monitor = async move {
            loop {
                match self.rpc.wait_for_read(&mut commands).await {
                    Ok(Read::Browse(reply)) => {
                        let _ = reply.send(self.browse().await);
                    }
                    Ok(Read::History(options, reply)) => {
                        let _ = reply.send(self.history_page(&options).await);
                    }
                    Err(reason) => return reason,
                }
                if let Some(reason) = self.terminal_reason() {
                    return reason;
                }
            }
        };
        (handle, monitor)
    }

    pub fn relay_generation(&self) -> Uuid {
        self.history.generation
    }

    pub async fn browse(&mut self) -> Result<RemoteSessionsSnapshot, RemoteHistoryError> {
        let response = self
            .rpc
            .call("project", "readTree", &[])
            .await
            .map_err(RemoteHistoryError::Rpc)?;
        let tree = to_json_value(&response).map_err(|_| RemoteHistoryError::InvalidProjectTree)?;
        self.history.snapshot(tree)
    }

    pub async fn history_page(
        &mut self,
        options: &RemoteHistoryOptions,
    ) -> Result<RemoteHistoryPage, RemoteHistoryError> {
        self.history.check_request(options)?;
        let snapshot = self.browse().await?;
        if !snapshot
            .sessions
            .iter()
            .any(|row| row.id == options.session_id && row.project_id == options.project_id)
        {
            return Err(RemoteHistoryError::SessionNotFound);
        }
        let mut request = vec![
            (
                "workspacePath".into(),
                RpcValue::String(self.history.workspace.clone()),
            ),
            (
                "sessionId".into(),
                RpcValue::String(options.session_id.clone()),
            ),
            (
                "limit".into(),
                RpcValue::Int(REMOTE_HISTORY_PAGE_LIMIT as i32),
            ),
            ("residency".into(), RpcValue::String("resident-only".into())),
        ];
        if let Some(before) = options.before_row_id {
            request.push(("beforeRowId".into(), RpcValue::Number(before.into())));
        }
        let response = self
            .rpc
            .call(
                "zcode-agent",
                "conversationRowsRangeV4",
                &[RpcValue::Object(request)],
            )
            .await
            .map_err(RemoteHistoryError::Rpc)?;
        let value = to_json_value(&response).map_err(|_| RemoteHistoryError::InvalidHistoryPage)?;
        let page = project_history_page(options, value)?;
        self.history.remember(&page);
        Ok(page)
    }
}

// Only a unique V4 header in the same revision and page can establish timing.
// A partial page may start after the header, or end before a turn finishes.
fn history_headers(rows: &[Value]) -> HashMap<&str, Option<&Value>> {
    let mut headers = HashMap::new();
    for row in rows {
        if row["kind"] == "turnHeader"
            && let Some(key) = row.as_object().and_then(turn_key)
            && valid_identifier(key)
        {
            headers
                .entry(key)
                .and_modify(|slot| *slot = None)
                .or_insert(Some(row));
        }
    }
    headers
}

fn turn_times(header: &Value, status: &str) -> Option<(u64, u64)> {
    let start = header["startedAt"].as_u64()?;
    let end = header["endedAt"].as_u64()?;
    (matches!(status, "completed" | "failed" | "interrupted")
        && start > 0
        && start <= end
        && end <= 8_640_000_000_000_000)
        .then_some((start, end))
}

fn project_history_page(
    options: &RemoteHistoryOptions,
    response: Value,
) -> Result<RemoteHistoryPage, RemoteHistoryError> {
    let session_id = &options.session_id;
    let page: RowsRange =
        serde_json::from_value(response).map_err(|_| RemoteHistoryError::InvalidHistoryPage)?;
    if !valid_identifier(&page.at_log_epoch)
        || page.at_seq > MAX_SAFE_REQUEST_ID
        || page.at_revision > MAX_SAFE_REQUEST_ID
        || (page.has_more && page.rows.is_empty())
        || page.rows.len() > REMOTE_HISTORY_PAGE_LIMIT as usize
    {
        return Err(RemoteHistoryError::InvalidHistoryPage);
    }
    if let Some(revision) = options.revision
        && (page.at_revision != revision
            || Some(page.at_log_epoch.as_str()) != options.log_epoch.as_deref())
    {
        return Err(RemoteHistoryError::HistoryChanged);
    }
    let headers = history_headers(&page.rows);
    let mut previous = None;
    let mut first_row_id = None;
    let mut messages = Vec::new();
    let mut total_text_bytes = 0usize;
    for row in &page.rows {
        let row_id = row
            .get("rowId")
            .and_then(Value::as_u64)
            .filter(|id| *id <= MAX_SAFE_REQUEST_ID)
            .ok_or(RemoteHistoryError::InvalidHistoryPage)?;
        if previous.is_some_and(|value| row_id <= value)
            || options.before_row_id.is_some_and(|value| row_id >= value)
        {
            return Err(RemoteHistoryError::InvalidHistoryPage);
        }
        previous = Some(row_id);
        first_row_id.get_or_insert(row_id);
        let role = match row.get("kind").and_then(Value::as_str) {
            Some("userInput") => "user",
            Some("assistantText") => "assistant",
            _ => continue,
        };
        if row.get("visibility").and_then(Value::as_str) != Some("visible") {
            continue;
        }
        let text = row
            .get("text")
            .and_then(Value::as_str)
            .ok_or(RemoteHistoryError::InvalidHistoryPage)?;
        if text.len() > MAX_TEXT_BYTES {
            return Err(RemoteHistoryError::PageTooLarge);
        }
        total_text_bytes = total_text_bytes
            .checked_add(text.len())
            .filter(|length| *length <= MAX_PAGE_TEXT_BYTES)
            .ok_or(RemoteHistoryError::PageTooLarge)?;
        let turn_id = row
            .as_object()
            .and_then(turn_key)
            .filter(|key| valid_identifier(key));
        let header = turn_id
            .and_then(|key| *headers.get(key)?)
            .filter(|row| row.get("visibility").is_none_or(|value| value == "visible"));
        let status = header.and_then(|row| map_turn_state(row["state"].as_str()));
        let (turn_started_at, turn_completed_at) = header
            .zip(status)
            .and_then(|(row, state)| turn_times(row, state))
            .unzip();
        messages.push(RemoteHistoryMessage {
            id: format!("{}:{}", session_id, row_id),
            role: role.to_owned(),
            text: text.to_owned(),
            timestamp: row.get("createdAt").and_then(Value::as_i64),
            turn_id: turn_id.map(str::to_owned),
            turn_status: status.map(str::to_owned),
            turn_started_at,
            turn_completed_at,
        });
    }
    Ok(RemoteHistoryPage {
        session_id: session_id.to_owned(),
        project_id: options.project_id.clone(),
        messages,
        history: RemoteHistoryCursor {
            relay_generation: options.relay_generation,
            has_more: page.has_more,
            before_row_id: page.has_more.then_some(first_row_id).flatten(),
            revision: page.at_revision,
            log_epoch: page.at_log_epoch,
        },
        read_only: true,
        notice: "仅显示 ZCode 标记为可见的用户和助手文字；远控历史为只读。".into(),
    })
}

pub(super) fn valid_identifier(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_IDENTIFIER_BYTES
        && value.trim() == value
        && !value.chars().any(char::is_control)
}
fn is_absolute_workspace(value: &str) -> bool {
    if value.len() > 4096 || value.trim() != value || value.chars().any(char::is_control) {
        return false;
    }
    if Path::new(value).is_absolute() {
        return true;
    }
    let bytes = value.as_bytes();
    bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'\\' | b'/')
}
fn same_workspace(first: &str, second: &str) -> bool {
    #[cfg(windows)]
    {
        first
            .replace('/', "\\")
            .eq_ignore_ascii_case(&second.replace('/', "\\"))
    }
    #[cfg(not(windows))]
    {
        first == second
    }
}

#[cfg(test)]
mod tests {
    use super::{
        RemoteHistoryError, RemoteHistoryOptions, RemoteHistoryReader, project_history_page,
    };
    use crate::rpc_codec::MAX_SAFE_REQUEST_ID;
    use serde_json::{Value, json};

    fn workspace() -> &'static str {
        if cfg!(windows) {
            r"C:\fixture\project"
        } else {
            "/fixture/project"
        }
    }
    fn tree() -> Value {
        json!({
            "projects": [
                {"id":"project-one","hostId":"local","name":"One","deleted":false,"roots":[{"rootPath":workspace(),"isPrimary":true}]},
                {"id":"project-remote","hostId":"ssh:host","name":"Remote","deleted":false,"roots":[{"rootPath":"/remote/project","isPrimary":true}]}
            ],
            "tasks": [
                {"taskId":"sess-one","projectId":"project-one","hostId":"local","provider":"glm","workspacePath":workspace(),"title":"Saved chat","updatedAt":10,"archived":false,"deleted":false,"model":"Flash"},
                {"taskId":"sess-remote","projectId":"project-remote","hostId":"ssh:host","provider":"glm","workspacePath":"/remote/project","title":"Remote chat","updatedAt":20,"archived":false,"deleted":false},
                {"taskId":"sess-other","hostId":"local","provider":"claude","workspacePath":workspace(),"title":"Other provider","updatedAt":30,"archived":false,"deleted":false}
            ]
        })
    }

    #[test]
    fn browse_projects_only_local_glm_sessions_without_returning_paths() {
        let result = RemoteHistoryReader::new(workspace())
            .snapshot(tree())
            .unwrap();
        assert!(result.connected && result.read_only);
        assert_eq!(result.projects.len(), 1);
        assert_eq!(result.sessions.len(), 1);
        assert_eq!(result.sessions[0].id, "sess-one");
        assert!(
            !serde_json::to_string(&result)
                .unwrap()
                .contains(workspace())
        );
    }

    #[test]
    fn history_selection_is_limited_to_the_bootstrapped_workspace_and_unique_roots() {
        let reader = RemoteHistoryReader::new(workspace());
        let mut changed = tree();
        changed["tasks"][0]["workspacePath"] = json!("C:/changed");
        changed["projects"][0]["roots"][0]["rootPath"] = json!("C:/changed");
        let result = reader.snapshot(changed).unwrap();
        assert!(result.sessions.is_empty() && result.projects.is_empty());
        let mut duplicate = tree();
        duplicate["projects"][1] = duplicate["projects"][0].clone();
        assert_eq!(
            reader.snapshot(duplicate),
            Err(RemoteHistoryError::InvalidProjectTree)
        );
        let mut ambiguous = tree();
        ambiguous["tasks"][1] = ambiguous["tasks"][0].clone();
        assert_eq!(
            reader.snapshot(ambiguous),
            Err(RemoteHistoryError::InvalidProjectTree)
        );
    }

    #[test]
    fn history_cursors_are_issued_for_one_relay_project_and_session() {
        let mut reader = RemoteHistoryReader::new(workspace());
        let mut options = RemoteHistoryOptions {
            relay_generation: reader.generation,
            project_id: Some("project-one".into()),
            session_id: "sess-one".into(),
            ..Default::default()
        };
        let page = project_history_page(&options, json!({
            "rows":[{"rowId":11,"kind":"reasoning"}],"atSeq":12,"atRevision":7,"atLogEpoch":"epoch-one","hasMore":true
        })).unwrap();
        assert!(page.messages.is_empty());
        options.before_row_id = page.history.before_row_id;
        options.log_epoch = Some(page.history.log_epoch.clone());
        options.revision = Some(page.history.revision);
        assert_eq!(
            reader.check_request(&options),
            Err(RemoteHistoryError::InvalidCursor)
        );
        reader.remember(&page);
        assert_eq!(reader.check_request(&options), Ok(()));
        let reconnected = RemoteHistoryReader::new(workspace());
        assert_eq!(
            reconnected.check_request(&options),
            Err(RemoteHistoryError::RelayChanged)
        );
        for other in [
            RemoteHistoryOptions {
                session_id: "other".into(),
                ..options.clone()
            },
            RemoteHistoryOptions {
                project_id: None,
                ..options.clone()
            },
            RemoteHistoryOptions {
                before_row_id: Some(10),
                ..options.clone()
            },
            RemoteHistoryOptions {
                revision: Some(8),
                ..options.clone()
            },
            RemoteHistoryOptions {
                log_epoch: Some("two".into()),
                ..options.clone()
            },
        ] {
            assert_eq!(
                reader.check_request(&other),
                Err(RemoteHistoryError::InvalidCursor)
            );
        }
    }

    #[test]
    fn history_returns_visible_user_and_assistant_text_only() {
        let page = project_history_page(&RemoteHistoryOptions {
            project_id: Some("project-one".into()), session_id: "sess-one".into(), ..Default::default()
        }, json!({
            "rows": [
                {"rowId":1,"kind":"userInput","visibility":"visible","text":"question","createdAt":100,"turnId":"turn-one"},
                {"rowId":2,"kind":"reasoning","visibility":"visible","text":"private reasoning"},
                {"rowId":3,"kind":"assistantText","visibility":"visible","text":"answer","createdAt":200,"productTurnId":"turn-one"},
                {"rowId":4,"kind":"assistantText","visibility":"hidden","text":"hidden"},
                {"rowId":5,"kind":"toolCall","visibility":"visible","text":"tool output"}
            ], "atSeq":5,"atRevision":7,"atLogEpoch":"epoch-one","hasMore":true
        })).unwrap();
        assert_eq!(page.messages.len(), 2);
        assert_eq!(page.messages[0].role, "user");
        assert_eq!(page.messages[1].role, "assistant");
        assert_eq!(page.history.before_row_id, Some(1));
        let encoded = serde_json::to_string(&page).unwrap();
        assert!(!encoded.contains("private reasoning"));
        assert!(!encoded.contains("tool output"));
    }

    #[test]
    fn history_uses_only_a_unique_matching_native_header_for_elapsed_time() {
        let start = 1_700_000_000_000_u64;
        let options = RemoteHistoryOptions {
            session_id: "session".into(),
            ..Default::default()
        };
        let mut data = json!({"atSeq":4,"atRevision":7,"atLogEpoch":"epoch","hasMore":false,"rows":[
            {"kind":"turnHeader","rowId":1,"productTurnId":"main","turnId":"legacy",
             "startedAt":start,"endedAt":start+125000,"activeMs":60000,"state":"completedSuccess","text":"hidden metadata"},
            {"kind":"assistantText","rowId":2,"productTurnId":"main","turnId":"follow-up",
             "visibility":"visible","text":"answer","createdAt":start+1000},
            {"kind":"assistantText","rowId":3,"turnId":"legacy","visibility":"visible","text":"partial"}
        ]});
        let read = |data: &Value| {
            project_history_page(&options, data.clone())
                .unwrap()
                .messages
        };
        let messages = read(&data);
        assert_eq!(messages[0].turn_status.as_deref(), Some("completed"));
        assert_eq!(messages[0].turn_started_at, Some(start));
        assert_eq!(messages[0].turn_completed_at, Some(start + 125000));
        assert!(messages[1].turn_status.is_none());
        assert!(messages[1].turn_started_at.is_none());
        assert!(
            !serde_json::to_string(&messages)
                .unwrap()
                .contains("hidden metadata")
        );
        for (field, value) in [
            ("endedAt", json!(start - 1)),
            ("endedAt", Value::Null),
            ("startedAt", json!(0)),
            ("state", json!("running")),
            ("state", json!("unknown")),
            ("visibility", json!("hidden")),
        ] {
            let mut invalid = data.clone();
            invalid["rows"][0][field] = value;
            let answer = &read(&invalid)[0];
            assert!(answer.turn_started_at.is_none() && answer.turn_completed_at.is_none());
        }
        let mut copy = data["rows"][0].clone();
        copy["rowId"] = json!(4);
        data["rows"].as_array_mut().unwrap().push(copy);
        assert!(read(&data)[0].turn_status.is_none());
    }

    #[test]
    fn resident_history_requires_an_exact_sequence_watermark() {
        let options = RemoteHistoryOptions {
            session_id: "sess-one".into(),
            ..Default::default()
        };
        let mut page = json!({"rows":[],"atRevision":7,"atLogEpoch":"epoch","hasMore":false});
        for seq in [Value::Null, json!("5"), json!(MAX_SAFE_REQUEST_ID + 1)] {
            page["atSeq"] = seq;
            assert_eq!(
                project_history_page(&options, page.clone()).unwrap_err(),
                RemoteHistoryError::InvalidHistoryPage
            );
        }
    }

    #[test]
    fn history_continuation_rejects_a_changed_revision() {
        let options = RemoteHistoryOptions {
            project_id: Some("project-one".into()),
            session_id: "sess-one".into(),
            before_row_id: Some(5),
            revision: Some(7),
            log_epoch: Some("epoch-one".into()),
            ..Default::default()
        };
        let error = project_history_page(
            &options,
            json!({"rows":[],"atSeq":5,"atRevision":8,"atLogEpoch":"epoch-one","hasMore":false}),
        )
        .unwrap_err();
        assert_eq!(error, RemoteHistoryError::HistoryChanged);
    }
}
