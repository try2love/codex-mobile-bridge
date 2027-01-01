use crate::presentation::{
    ComposerCapabilities, NativeImageRef, SavedAttachment, composer_presentation, map_attachments,
    valid_image_source,
};
use crate::reply_metadata::{ModelUsageRecord, TranscriptMessageRow, resolve_reply_models};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

const DEFAULT_HISTORY_LIMIT: usize = 40;
const MAX_HISTORY_LIMIT: usize = 100;

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SavedHistoryError {
    PathChanged,
    TranscriptUnavailable,
    DatabaseUnavailable,
    SessionNotFound,
    ArchivedSession,
    InvalidWorkspace,
    UnopenedOrArchived,
    HistoryChanged,
    InvalidImageReference,
    ImageNotInSession,
    ImageUnavailable,
    ImageChanged,
    ImageIncomplete,
}

impl fmt::Display for SavedHistoryError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::PathChanged => "ZCode 本机历史数据库路径已变化",
            Self::TranscriptUnavailable => "暂时无法读取 ZCode 本机聊天记录",
            Self::DatabaseUnavailable => "暂时无法读取 ZCode 本机历史",
            Self::SessionNotFound => "找不到此本机 ZCode 聊天",
            Self::ArchivedSession => "无法继续已归档的 ZCode 会话",
            Self::InvalidWorkspace => "ZCode 原项目目录无效",
            Self::UnopenedOrArchived => "请先在 ZCode 打开未归档的聊天",
            Self::HistoryChanged => "ZCode 历史已变化，请重新打开聊天",
            Self::InvalidImageReference => "ZCode 图片引用无效",
            Self::ImageNotInSession => "图片已不属于此聊天",
            Self::ImageUnavailable => "ZCode 原生图片不可用",
            Self::ImageChanged => "ZCode 原生图片已变化",
            Self::ImageIncomplete => "ZCode 原生图片不完整",
        })
    }
}

impl std::error::Error for SavedHistoryError {}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedSessionCapabilities {
    pub send: bool,
    pub resume: bool,
    pub stop: bool,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedListCapabilities {
    pub create: bool,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedSession {
    pub id: String,
    pub provider: String,
    pub host: String,
    pub backend: String,
    pub title: String,
    pub cwd: String,
    pub updated_at: i64,
    pub archived: bool,
    #[serde(default)]
    pub model: Option<String>,
    pub model_display_name: String,
    pub composer_capabilities: ComposerCapabilities,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    pub status: String,
    pub runtime_known: bool,
    pub requests: Vec<Value>,
    pub read_only: bool,
    pub connection_state: String,
    pub capabilities: SavedSessionCapabilities,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub index_only: bool,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedSessionsList {
    pub sessions: Vec<SavedSession>,
    pub connected: bool,
    pub read_only: bool,
    pub capabilities: SavedListCapabilities,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedDetailOptions {
    #[serde(default)]
    pub history_before: Option<String>,
    #[serde(default)]
    pub history_sync: bool,
    #[serde(default)]
    pub history_limit: Option<usize>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedHistoryCursor {
    pub has_more: bool,
    pub before: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedMessageRow {
    pub id: String,
    pub role: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timestamp: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phase: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attachments: Option<Vec<SavedAttachment>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub activity_input_length: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub activity_output_offset: Option<usize>,
    #[serde(skip)]
    pub recorded_edit: Option<SavedEdit>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SavedEdit {
    pub path: String,
    pub before: String,
    pub after: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedSessionDetail {
    pub session: SavedSession,
    pub read_only: bool,
    pub messages: Vec<SavedMessageRow>,
    pub requests: Vec<Value>,
    pub capabilities: SavedSessionCapabilities,
    pub history: SavedHistoryCursor,
    pub notice: String,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskIndexRow {
    pub task_id: String,
    pub title: String,
    pub workspace_path: Option<String>,
    pub updated_at: i64,
    pub archived: bool,
    pub deleted: bool,
    pub host_id: String,
    pub provider: String,
    pub workspace_identity: Option<String>,
    pub model: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TranscriptSessionRow {
    pub id: String,
    pub directory: Option<String>,
    pub time_deleted: Option<i64>,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TranscriptPartRow {
    pub id: String,
    pub session_id: String,
    pub message_id: String,
    pub sequence: i64,
    pub time_created: i64,
    pub data: Value,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedHistorySnapshot {
    pub tasks: Vec<TaskIndexRow>,
    pub sessions: Vec<TranscriptSessionRow>,
    pub messages: Vec<TranscriptMessageRow>,
    pub parts: Vec<TranscriptPartRow>,
    #[serde(default)]
    pub model_usage: Option<Vec<ModelUsageRecord>>,
    #[serde(default)]
    pub revision: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct VerifiedHistoryPaths {
    pub index_db: PathBuf,
    pub transcript_db: PathBuf,
}

/// Verify `home` is named `v2` and neither `tasks-index.sqlite` nor `../cli/db/db.sqlite`
/// (nor their `-wal`, `-shm`, `-journal` sidecars) traverse symlinks or Windows reparse points.
/// Missing databases return `Ok(None)` without creating files.
pub fn verify_history_paths(
    home: &Path,
) -> Result<Option<VerifiedHistoryPaths>, SavedHistoryError> {
    if home.file_name().and_then(|name| name.to_str()) != Some("v2") {
        return Ok(None);
    }
    let Some(parent) = home.parent() else {
        return Ok(None);
    };
    let index_db = home.join("tasks-index.sqlite");
    let transcript_db = parent.join("cli").join("db").join("db.sqlite");
    let index_exists = checked_db(&index_db)?;
    let transcript_exists = checked_db(&transcript_db)?;
    if !index_exists || !transcript_exists {
        return Ok(None);
    }
    Ok(Some(VerifiedHistoryPaths {
        index_db,
        transcript_db,
    }))
}

/// Check only `tasks-index.sqlite` and its sidecars for cold-resume fallback when
/// the CLI transcript database cannot be attached due to legacy JSON expression index rules.
pub fn verify_index_only_path(home: &Path) -> Result<Option<PathBuf>, SavedHistoryError> {
    if home.file_name().and_then(|name| name.to_str()) != Some("v2") {
        return Ok(None);
    }
    let index_db = home.join("tasks-index.sqlite");
    if !checked_db(&index_db)? {
        return Ok(None);
    }
    Ok(Some(index_db))
}

fn checked_db(path: &Path) -> Result<bool, SavedHistoryError> {
    let base = path.as_os_str().to_string_lossy();
    let candidates = [
        path.to_path_buf(),
        PathBuf::from(format!("{base}-wal")),
        PathBuf::from(format!("{base}-shm")),
        PathBuf::from(format!("{base}-journal")),
    ];
    for member in &candidates {
        let metadata = match fs::symlink_metadata(member) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => return Err(SavedHistoryError::PathChanged),
        };
        if !metadata.is_file() || is_link_or_reparse(&metadata) {
            return Err(SavedHistoryError::PathChanged);
        }
        let canonical = member
            .canonicalize()
            .map_err(|_| SavedHistoryError::PathChanged)?;
        if !same_canonical_member(member, &canonical) {
            return Err(SavedHistoryError::PathChanged);
        }
    }
    Ok(path.is_file())
}

fn is_link_or_reparse(metadata: &fs::Metadata) -> bool {
    let symlink = metadata.file_type().is_symlink();
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        symlink || (metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0)
    }
    #[cfg(not(windows))]
    {
        symlink
    }
}

fn same_canonical_member(member: &Path, canonical: &Path) -> bool {
    #[cfg(windows)]
    {
        normalize_windows_separators(strip_windows_verbatim(&member.to_string_lossy()))
            .eq_ignore_ascii_case(&normalize_windows_separators(strip_windows_verbatim(
                &canonical.to_string_lossy(),
            )))
    }
    #[cfg(not(windows))]
    {
        member == canonical
    }
}

#[cfg(windows)]
fn normalize_windows_separators(path: &str) -> String {
    path.replace('/', "\\")
}

fn strip_windows_verbatim(path: &str) -> &str {
    path.strip_prefix(r"\\?\").unwrap_or(path)
}

pub fn same_cwd(saved: Option<&str>, runtime: Option<&str>) -> bool {
    let (Some(saved), Some(runtime)) = (saved, runtime) else {
        return false;
    };
    if saved.is_empty() || runtime.is_empty() {
        return false;
    }
    if saved == runtime {
        return true;
    }
    #[cfg(windows)]
    {
        let Ok(first) = Path::new(saved).canonicalize() else {
            return false;
        };
        let Ok(second) = Path::new(runtime).canonicalize() else {
            return false;
        };
        first == second
    }
    #[cfg(not(windows))]
    {
        false
    }
}

fn is_absolute_workspace(path: &str) -> bool {
    !path.is_empty()
        && (path.starts_with('/')
            || Path::new(path).is_absolute()
            || is_windows_drive_absolute(path))
}

fn is_windows_drive_absolute(path: &str) -> bool {
    let stripped = strip_windows_verbatim(path);
    let bytes = stripped.as_bytes();
    bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'\\' | b'/')
}

impl SavedHistorySnapshot {
    fn resolve_session(
        &self,
        task: &TaskIndexRow,
        allow_index_only: bool,
    ) -> Option<(SavedSession, bool)> {
        if task.deleted
            || task.host_id != "local"
            || task.provider != "glm"
            || task.workspace_identity.is_some()
        {
            return None;
        }
        let transcript = self.sessions.iter().find(|s| s.id == task.task_id);
        if let Some(transcript) = transcript
            && transcript.time_deleted.is_some()
        {
            return None;
        }

        let index_only = match transcript {
            None => {
                let cwd = task.workspace_path.as_deref()?;
                if !allow_index_only || !is_absolute_workspace(cwd) {
                    return None;
                }
                true
            }
            Some(session) => {
                if !same_cwd(task.workspace_path.as_deref(), session.directory.as_deref()) {
                    return None;
                }
                false
            }
        };

        let cwd = task.workspace_path.clone().unwrap_or_default();
        let presentation = composer_presentation(task.model.as_deref(), None);
        Some((
            SavedSession {
                id: task.task_id.clone(),
                provider: "zcode".into(),
                host: "local".into(),
                backend: "desktop".into(),
                title: task.title.clone(),
                cwd,
                updated_at: task.updated_at,
                archived: task.archived,
                model: task.model.clone(),
                model_display_name: presentation.model_display_name,
                composer_capabilities: presentation.composer_capabilities,
                effort: presentation.effort,
                status: "unknown".into(),
                runtime_known: false,
                requests: Vec::new(),
                read_only: true,
                connection_state: "detached".into(),
                capabilities: SavedSessionCapabilities::default(),
                index_only,
            },
            index_only,
        ))
    }

    pub fn saved_target(&self, session_id: &str) -> Result<SavedSession, SavedHistoryError> {
        self.target_internal(session_id, true)
    }

    fn target_internal(
        &self,
        session_id: &str,
        allow_index_only: bool,
    ) -> Result<SavedSession, SavedHistoryError> {
        let task = self
            .tasks
            .iter()
            .find(|t| t.task_id == session_id)
            .ok_or(SavedHistoryError::SessionNotFound)?;
        let (mut session, index_only) = self
            .resolve_session(task, allow_index_only)
            .ok_or(SavedHistoryError::SessionNotFound)?;
        session.index_only = index_only;
        Ok(session)
    }

    pub fn saved_sessions(&self) -> SavedSessionsList {
        let mut tasks: Vec<&TaskIndexRow> = self.tasks.iter().collect();
        tasks.sort_by_key(|task| std::cmp::Reverse(task.updated_at));
        let sessions = tasks
            .into_iter()
            .filter_map(|task| self.resolve_session(task, false).map(|(s, _)| s))
            .collect();
        SavedSessionsList {
            sessions,
            connected: false,
            read_only: true,
            capabilities: SavedListCapabilities { create: false },
        }
    }

    pub fn resume_workspace(&self, session_id: &str) -> Result<String, SavedHistoryError> {
        let session = self.saved_target(session_id)?;
        validate_resume_row(&session.cwd, session.archived)
    }

    pub fn resume_workspace_from_tasks_only(
        tasks: &[TaskIndexRow],
        session_id: &str,
    ) -> Result<String, SavedHistoryError> {
        let matches: Vec<&TaskIndexRow> = tasks
            .iter()
            .filter(|t| {
                t.task_id == session_id
                    && !t.deleted
                    && t.host_id == "local"
                    && t.provider == "glm"
                    && t.workspace_identity.is_none()
            })
            .collect();
        if matches.len() != 1 {
            return Err(SavedHistoryError::SessionNotFound);
        }
        let cwd = matches[0].workspace_path.as_deref().unwrap_or_default();
        validate_resume_row(cwd, matches[0].archived)
    }

    pub fn send_boundary(&self, session_id: &str) -> Result<(String, i64), SavedHistoryError> {
        let session = self.target_internal(session_id, false)?;
        if session.archived || session.title.is_empty() {
            return Err(SavedHistoryError::UnopenedOrArchived);
        }
        let max_seq = self
            .messages
            .iter()
            .filter(|m| m.session_id == session_id)
            .map(|m| m.sequence)
            .max()
            .unwrap_or(-1);
        Ok((session.title, max_seq))
    }

    pub fn saved_detail(
        &self,
        session_id: &str,
        options: &SavedDetailOptions,
    ) -> Result<SavedSessionDetail, SavedHistoryError> {
        let include_process = options.history_sync;
        let limit = options
            .history_limit
            .unwrap_or(DEFAULT_HISTORY_LIMIT)
            .clamp(1, MAX_HISTORY_LIMIT);
        let session = self.saved_target(session_id)?;
        if session.index_only {
            let capabilities = session.capabilities;
            return Ok(SavedSessionDetail {
                session,
                read_only: true,
                messages: Vec::new(),
                requests: Vec::new(),
                capabilities,
                history: SavedHistoryCursor {
                    has_more: false,
                    before: None,
                    revision: None,
                },
                notice: "此聊天尚无已保存的消息。".into(),
            });
        }

        let boundary = if let Some(before_id) = options.history_before.as_deref() {
            if !before_id.is_empty() {
                let anchor = self
                    .messages
                    .iter()
                    .find(|m| m.session_id == session_id && m.id == before_id)
                    .ok_or(SavedHistoryError::HistoryChanged)?;
                Some((anchor.sequence, anchor.time_created, anchor.id.as_str()))
            } else {
                None
            }
        } else {
            None
        };

        let mut parts_by_message: HashMap<&str, Vec<&TranscriptPartRow>> = HashMap::new();
        for part in &self.parts {
            if part.session_id == session_id {
                parts_by_message
                    .entry(part.message_id.as_str())
                    .or_default()
                    .push(part);
            }
        }
        for list in parts_by_message.values_mut() {
            list.sort_by(|a, b| {
                (a.sequence, a.time_created, a.id.as_str()).cmp(&(
                    b.sequence,
                    b.time_created,
                    b.id.as_str(),
                ))
            });
        }

        let mut candidates: Vec<&TranscriptMessageRow> = self
            .messages
            .iter()
            .filter(|m| {
                if m.session_id != session_id {
                    return false;
                }
                if let Some((b_seq, b_time, b_id)) = boundary
                    && (m.sequence, m.time_created, m.id.as_str()) >= (b_seq, b_time, b_id)
                {
                    return false;
                }
                is_visible_message(m, &parts_by_message, include_process)
            })
            .collect();

        candidates.sort_by(|a, b| {
            (b.sequence, b.time_created, b.id.as_str()).cmp(&(
                a.sequence,
                a.time_created,
                a.id.as_str(),
            ))
        });

        let has_more = candidates.len() > limit;
        let before = if has_more {
            Some(candidates[limit - 1].id.clone())
        } else {
            None
        };

        let page_slice = &candidates[..candidates.len().min(limit)];
        let assistant_ids: Vec<String> = page_slice
            .iter()
            .rev()
            .filter(|m| m.data.get("role").and_then(Value::as_str) == Some("assistant"))
            .map(|m| m.id.clone())
            .collect();
        let reply_models = resolve_reply_models(
            session_id,
            &self.messages,
            self.model_usage.as_deref(),
            &assistant_ids,
        );

        let mut messages = Vec::new();
        for row in page_slice.iter().rev() {
            let role = row
                .data
                .get("role")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let turn_id = row
                .data
                .pointer("/anchor/turnId")
                .and_then(Value::as_str)
                .filter(|id| !id.is_empty())
                .map(str::to_owned);
            let phase = if include_process
                && role == "assistant"
                && row.data.get("finish").and_then(Value::as_str) == Some("tool-calls")
            {
                Some("commentary".to_owned())
            } else {
                None
            };

            let attachments = if role == "user" {
                extract_message_files(&row.data).and_then(|files| {
                    if files.is_empty() {
                        None
                    } else {
                        let cmd = extract_source_command(&row.data);
                        Some(map_attachments(session_id, files, cmd))
                    }
                })
            } else {
                None
            };

            let mut texts = Vec::new();
            let mut process_rows = Vec::new();
            if let Some(parts) = parts_by_message.get(row.id.as_str()) {
                for part in parts {
                    if is_visible_text_part(&part.data) {
                        if let Some(text) = part.data.get("text").and_then(Value::as_str) {
                            texts.push(text);
                        }
                    } else if include_process
                        && role == "assistant"
                        && is_visible_process_part(&part.data)
                    {
                        process_rows.push(build_process_part(part, turn_id.as_deref()));
                    }
                }
            }

            let model_meta = reply_models.get(&row.id);
            let message_text = texts.join("\n");
            let has_attachments = attachments.as_ref().is_some_and(|list| !list.is_empty());

            if include_process {
                messages.extend(process_rows);
                if !message_text.is_empty() || has_attachments {
                    messages.push(SavedMessageRow {
                        id: row.id.clone(),
                        role: role.to_owned(),
                        kind: None,
                        title: None,
                        tool_name: None,
                        status: None,
                        text: message_text,
                        timestamp: Some(row.time_created),
                        turn_id,
                        turn_status: (role == "assistant" && row.data["finish"] == "stop")
                            .then(|| "completed".to_owned()),
                        phase,
                        model: model_meta.map(|m| m.model.clone()),
                        effort: model_meta.and_then(|m| m.effort.clone()),
                        attachments,
                        activity_input_length: None,
                        activity_output_offset: None,
                        recorded_edit: None,
                    });
                }
            } else {
                messages.push(SavedMessageRow {
                    id: row.id.clone(),
                    role: role.to_owned(),
                    kind: None,
                    title: None,
                    tool_name: None,
                    status: None,
                    text: message_text,
                    timestamp: Some(row.time_created),
                    turn_id,
                    turn_status: None,
                    phase,
                    model: model_meta.map(|m| m.model.clone()),
                    effort: model_meta.and_then(|m| m.effort.clone()),
                    attachments,
                    activity_input_length: None,
                    activity_output_offset: None,
                    recorded_edit: None,
                });
            }
        }

        let revision = if include_process {
            self.revision.clone()
        } else {
            None
        };
        let capabilities = session.capabilities;
        Ok(SavedSessionDetail {
            session,
            read_only: true,
            messages,
            requests: Vec::new(),
            capabilities,
            history: SavedHistoryCursor {
                has_more,
                before,
                revision,
            },
            notice: "当前为本机保存的聊天文字，仅供查看。".into(),
        })
    }

    pub fn saved_prefix(
        &self,
        session_id: &str,
        workspace: &str,
        native_rows: &[Value],
    ) -> Option<String> {
        let oldest = native_rows.iter().find(|row| {
            row.get("visibility").and_then(Value::as_str) == Some("visible")
                && matches!(
                    row.get("kind").and_then(Value::as_str),
                    Some("userInput" | "assistantText")
                )
        })?;
        let identifier = oldest
            .get("entityId")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())?;
        let detail = self
            .saved_detail(
                session_id,
                &SavedDetailOptions {
                    history_before: Some(identifier.to_owned()),
                    history_sync: true,
                    history_limit: Some(1),
                },
            )
            .ok()?;
        if !same_cwd(Some(workspace), Some(&detail.session.cwd)) || detail.messages.is_empty() {
            return None;
        }
        Some(identifier.to_owned())
    }

    /// Confirm exactly one new visible user message matching `text` within `[started_ms, started_ms + 30_000]`.
    pub fn new_user_message(
        &self,
        session_id: &str,
        after_sequence: i64,
        started_ms: i64,
        expected_text: &str,
    ) -> Result<Option<String>, SavedHistoryError> {
        self.target_internal(session_id, false)?;
        let end_ms = started_ms.saturating_add(30_000);
        let matching: Vec<&TranscriptMessageRow> = self
            .messages
            .iter()
            .filter(|m| {
                m.session_id == session_id
                    && m.sequence > after_sequence
                    && (started_ms..=end_ms).contains(&m.time_created)
                    && m.data.get("role").and_then(Value::as_str) == Some("user")
                    && m.data
                        .pointer("/semantics/uiVisibility")
                        .and_then(Value::as_str)
                        == Some("visible")
                    && !json_truthy(m.data.get("synthetic"))
            })
            .take(2)
            .collect();
        if matching.len() != 1 {
            return Ok(None);
        }
        let mid = &matching[0].id;
        let mut parts: Vec<&TranscriptPartRow> = self
            .parts
            .iter()
            .filter(|p| {
                p.session_id == session_id && &p.message_id == mid && is_visible_text_part(&p.data)
            })
            .collect();
        if parts.is_empty() {
            return Ok(None);
        }
        parts.sort_by(|a, b| {
            (a.sequence, a.time_created, a.id.as_str()).cmp(&(
                b.sequence,
                b.time_created,
                b.id.as_str(),
            ))
        });
        let combined = parts
            .into_iter()
            .filter_map(|p| p.data.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("\n");
        Ok((combined == expected_text).then(|| mid.clone()))
    }

    pub fn native_reply_models(
        &self,
        session_id: &str,
        workspace: &str,
        assistant_ids: &[String],
    ) -> BTreeMap<String, crate::reply_metadata::ReplyMetadata> {
        if assistant_ids.is_empty() {
            return BTreeMap::new();
        }
        let Ok(target) = self.target_internal(session_id, false) else {
            return BTreeMap::new();
        };
        if !same_cwd(Some(&target.cwd), Some(workspace)) {
            return BTreeMap::new();
        }
        resolve_reply_models(
            session_id,
            &self.messages,
            self.model_usage.as_deref(),
            assistant_ids,
        )
    }

    pub fn verify_image_membership(
        &self,
        session_id: &str,
        source: &NativeImageRef,
    ) -> Result<String, SavedHistoryError> {
        let artifact_id = valid_image_source(session_id, source)
            .ok_or(SavedHistoryError::InvalidImageReference)?;
        self.target_internal(session_id, false)?;

        let visible_user_messages: HashSet<&str> = self
            .messages
            .iter()
            .filter(|m| {
                m.session_id == session_id
                    && m.data.get("role").and_then(Value::as_str) == Some("user")
                    && m.data
                        .pointer("/semantics/uiVisibility")
                        .and_then(Value::as_str)
                        == Some("visible")
                    && !json_truthy(m.data.get("synthetic"))
            })
            .map(|m| m.id.as_str())
            .collect();

        let belongs = self.parts.iter().any(|p| {
            p.session_id == session_id
                && visible_user_messages.contains(p.message_id.as_str())
                && p.data.get("type").and_then(Value::as_str) == Some("file")
                && p.data.get("url").and_then(Value::as_str) == Some(source.reference.as_str())
                && p.data.get("mime").and_then(Value::as_str) == Some(source.mime.as_str())
                && is_visible_part_flags(&p.data)
        });
        if !belongs {
            return Err(SavedHistoryError::ImageNotInSession);
        }
        Ok(artifact_id)
    }

    /// Read a verified native ZCode image data-URL artifact without following symlinks/reparse points.
    pub fn read_native_image(
        &self,
        home: &Path,
        session_id: &str,
        source: &NativeImageRef,
    ) -> Result<(String, String), SavedHistoryError> {
        let artifact_id = self.verify_image_membership(session_id, source)?;
        let storage_root = home.parent().ok_or(SavedHistoryError::ImageUnavailable)?;
        let artifact_dir =
            check_no_symlink_directory(storage_root, &["cli", "artifacts", session_id])?;

        let suffix = format!("-{artifact_id}.txt");
        let mut matches = Vec::new();
        for entry in fs::read_dir(&artifact_dir).map_err(|_| SavedHistoryError::ImageUnavailable)? {
            let entry = entry.map_err(|_| SavedHistoryError::ImageUnavailable)?;
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            if is_prompt_attachment_filename(&name, &suffix) {
                matches.push(name);
            }
        }
        if matches.len() != 1 {
            return Err(SavedHistoryError::ImageUnavailable);
        }
        let target = artifact_dir.join(&matches[0]);
        let meta = fs::symlink_metadata(&target).map_err(|_| SavedHistoryError::ImageChanged)?;
        if !meta.is_file() || is_link_or_reparse(&meta) {
            return Err(SavedHistoryError::ImageChanged);
        }
        let canonical_dir = artifact_dir
            .canonicalize()
            .map_err(|_| SavedHistoryError::ImageChanged)?;
        let canonical_file = target
            .canonicalize()
            .map_err(|_| SavedHistoryError::ImageChanged)?;
        if canonical_file.parent() != Some(canonical_dir.as_path()) {
            return Err(SavedHistoryError::ImageChanged);
        }

        let prefix = format!("data:{};base64,", source.mime);
        let encoded_size = (source.size.div_ceil(3) * 4) as usize;
        let expected_total = prefix.len() + encoded_size;
        if meta.len() != expected_total as u64 {
            return Err(SavedHistoryError::ImageChanged);
        }
        let raw = fs::read(&canonical_file).map_err(|_| SavedHistoryError::ImageChanged)?;
        if raw.len() != expected_total || !raw.starts_with(prefix.as_bytes()) {
            return Err(SavedHistoryError::ImageChanged);
        }
        let payload = &raw[prefix.len()..];
        if payload.len() != encoded_size || !payload.is_ascii() {
            return Err(SavedHistoryError::ImageIncomplete);
        }
        let encoded = std::str::from_utf8(payload)
            .map_err(|_| SavedHistoryError::ImageChanged)?
            .to_owned();
        Ok((source.mime.clone(), encoded))
    }
}

fn check_no_symlink_directory(root: &Path, parts: &[&str]) -> Result<PathBuf, SavedHistoryError> {
    let root_meta = fs::symlink_metadata(root).map_err(|_| SavedHistoryError::ImageUnavailable)?;
    if !root_meta.is_dir() || is_link_or_reparse(&root_meta) {
        return Err(SavedHistoryError::ImageUnavailable);
    }
    let mut current = root.to_path_buf();
    for part in parts {
        if part.is_empty()
            || *part == "."
            || *part == ".."
            || part.contains('/')
            || part.contains('\\')
        {
            return Err(SavedHistoryError::ImageUnavailable);
        }
        current.push(part);
        let meta =
            fs::symlink_metadata(&current).map_err(|_| SavedHistoryError::ImageUnavailable)?;
        if !meta.is_dir() || is_link_or_reparse(&meta) {
            return Err(SavedHistoryError::ImageUnavailable);
        }
    }
    Ok(current)
}

fn is_prompt_attachment_filename(name: &str, suffix: &str) -> bool {
    let Some(middle) = name
        .strip_prefix("prompt-attachment-upload-")
        .and_then(|rest| rest.strip_suffix(suffix))
    else {
        return false;
    };
    !middle.is_empty()
        && middle
            .chars()
            .all(|ch| ch.is_alphanumeric() || ch == '_' || ch == '-')
}

fn validate_resume_row(cwd: &str, archived: bool) -> Result<String, SavedHistoryError> {
    if archived {
        return Err(SavedHistoryError::ArchivedSession);
    }
    if !is_absolute_workspace(cwd) {
        return Err(SavedHistoryError::InvalidWorkspace);
    }
    Ok(cwd.to_owned())
}

fn json_truthy(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => false,
        Some(Value::Bool(flag)) => *flag,
        Some(Value::Number(num)) => num.as_i64().is_some_and(|n| n != 0),
        Some(Value::String(s)) => !s.is_empty() && s != "0",
        Some(_) => true,
    }
}

fn is_visible_part_flags(data: &Value) -> bool {
    !json_truthy(data.get("synthetic"))
        && !json_truthy(data.get("ignored"))
        && data
            .pointer("/metadata/visibility")
            .and_then(Value::as_str)
            .unwrap_or("visible")
            == "visible"
}

fn is_visible_text_part(data: &Value) -> bool {
    data.get("type").and_then(Value::as_str) == Some("text") && is_visible_part_flags(data)
}

fn is_visible_process_part(data: &Value) -> bool {
    matches!(
        data.get("type").and_then(Value::as_str),
        Some("reasoning" | "tool")
    ) && is_visible_part_flags(data)
}

fn extract_message_files(data: &Value) -> Option<&[Value]> {
    data.pointer("/metadata/conversationInputIntent/attachments")
        .and_then(Value::as_array)
        .or_else(|| {
            data.pointer("/metadata/inputIntent/attachmentRefs")
                .and_then(Value::as_array)
        })
        .map(Vec::as_slice)
}

fn extract_source_command(data: &Value) -> Option<&str> {
    data.pointer("/metadata/conversationInputIntent/sourceCommandId")
        .and_then(Value::as_str)
        .or_else(|| {
            data.pointer("/metadata/inputIntent/sourceCommandId")
                .and_then(Value::as_str)
        })
}

fn is_visible_message(
    message: &TranscriptMessageRow,
    parts_by_message: &HashMap<&str, Vec<&TranscriptPartRow>>,
    include_process: bool,
) -> bool {
    let role = message.data.get("role").and_then(Value::as_str);
    if !matches!(role, Some("user" | "assistant")) {
        return false;
    }
    if message
        .data
        .pointer("/semantics/uiVisibility")
        .and_then(Value::as_str)
        != Some("visible")
    {
        return false;
    }
    if json_truthy(message.data.get("synthetic")) {
        return false;
    }
    if role == Some("user")
        && extract_message_files(&message.data).is_some_and(|files| !files.is_empty())
    {
        return true;
    }
    parts_by_message
        .get(message.id.as_str())
        .is_some_and(|parts| {
            parts.iter().any(|p| {
                is_visible_text_part(&p.data)
                    || (include_process && is_visible_process_part(&p.data))
            })
        })
}

fn format_tool_field(value: Option<&Value>) -> String {
    let Some(value) = value else {
        return String::new();
    };
    match value {
        Value::Null => String::new(),
        Value::Bool(false) => String::new(),
        Value::String(text) => text.clone(),
        Value::Array(items) if items.is_empty() => String::new(),
        Value::Object(map) if map.is_empty() => String::new(),
        other => serde_json::to_string(other).unwrap_or_default(),
    }
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    text.chars().take(max_chars).collect()
}

fn saved_edit(state: &Value) -> Option<SavedEdit> {
    let meta = &state["metadata"];
    let edit = &meta["filediff"];
    if state["status"] != "completed"
        || [state, meta, edit].iter().any(|record| {
            !record["error"].is_null()
                || record["truncated"] == true
                || record["isError"] == true
                || record["success"] == false
        })
    {
        return None;
    }
    let path = edit["file"].as_str()?;
    if state["input"]
        .get("filePath")
        .is_some_and(|target| target != path)
    {
        return None;
    }
    Some(SavedEdit {
        path: path.to_owned(),
        before: edit["before"].as_str()?.to_owned(),
        after: edit["after"].as_str()?.to_owned(),
    })
}

fn build_process_part(part: &TranscriptPartRow, turn_id: Option<&str>) -> SavedMessageRow {
    let part_type = part
        .data
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or("reasoning");
    if part_type == "tool" {
        let state = part.data.get("state").filter(|v| v.is_object());
        let raw_tool = part
            .data
            .get("tool")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or("工具");
        let tool = truncate_chars(raw_tool, 160);
        let input_field = format_tool_field(state.and_then(|s| s.get("input")));
        let output_field = format_tool_field(state.and_then(|s| s.get("output")));
        let error_field = format_tool_field(state.and_then(|s| s.get("error")));

        let input_chars = input_field.chars().count();
        let has_rest = !output_field.is_empty() || !error_field.is_empty();
        let output_offset = input_chars + if input_chars > 0 && has_rest { 2 } else { 0 };

        let text = [input_field, output_field, error_field]
            .into_iter()
            .filter(|field| !field.is_empty())
            .collect::<Vec<_>>()
            .join("\n\n");

        SavedMessageRow {
            id: format!("part:{}", part.id),
            role: "activity".into(),
            kind: Some("toolCall".into()),
            title: Some(tool.clone()),
            tool_name: Some(tool),
            status: state
                .and_then(|s| s.get("status"))
                .and_then(Value::as_str)
                .map(str::to_owned),
            text,
            timestamp: None,
            turn_id: turn_id.map(str::to_owned),
            turn_status: None,
            phase: None,
            model: None,
            effort: None,
            attachments: None,
            activity_input_length: Some(input_chars),
            activity_output_offset: Some(output_offset),
            recorded_edit: state.and_then(saved_edit),
        }
    } else {
        let text = part
            .data
            .get("text")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        SavedMessageRow {
            id: format!("part:{}", part.id),
            role: "reasoning".into(),
            kind: Some("reasoning".into()),
            title: Some("思考摘要".into()),
            tool_name: None,
            status: None,
            text,
            timestamp: None,
            turn_id: turn_id.map(str::to_owned),
            turn_status: None,
            phase: None,
            model: None,
            effort: None,
            attachments: None,
            activity_input_length: None,
            activity_output_offset: None,
            recorded_edit: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reply_metadata::ModelUsageRecord;
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    use serde_json::json;

    struct TempTree {
        root: PathBuf,
    }

    impl TempTree {
        fn new(tag: &str) -> Self {
            let base = std::env::temp_dir()
                .canonicalize()
                .unwrap_or_else(|_| std::env::temp_dir());
            let root = base.join(format!("cmb-zcode-{tag}-{}", uuid::Uuid::new_v4()));
            fs::create_dir_all(&root).unwrap();
            Self { root }
        }
    }

    impl Drop for TempTree {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    fn base_fixture(workspace: &str, other_workspace: &str) -> SavedHistorySnapshot {
        let tasks = vec![
            TaskIndexRow {
                task_id: "sess_ok".into(),
                title: "Saved".into(),
                workspace_path: Some(workspace.into()),
                updated_at: 1,
                archived: false,
                deleted: false,
                host_id: "local".into(),
                provider: "glm".into(),
                workspace_identity: None,
                model: Some("Flash".into()),
            },
            TaskIndexRow {
                task_id: "sess_deleted".into(),
                title: String::new(),
                workspace_path: Some(workspace.into()),
                updated_at: 1,
                archived: false,
                deleted: true,
                host_id: "local".into(),
                provider: "glm".into(),
                workspace_identity: None,
                model: Some("Flash".into()),
            },
            TaskIndexRow {
                task_id: "sess_remote".into(),
                title: String::new(),
                workspace_path: Some(workspace.into()),
                updated_at: 1,
                archived: false,
                deleted: false,
                host_id: "ssh:host".into(),
                provider: "glm".into(),
                workspace_identity: None,
                model: Some("Flash".into()),
            },
            TaskIndexRow {
                task_id: "sess_mismatch".into(),
                title: String::new(),
                workspace_path: Some(workspace.into()),
                updated_at: 1,
                archived: false,
                deleted: false,
                host_id: "local".into(),
                provider: "glm".into(),
                workspace_identity: None,
                model: Some("Flash".into()),
            },
            TaskIndexRow {
                task_id: "sess_archived".into(),
                title: "Archived".into(),
                workspace_path: Some(workspace.into()),
                updated_at: 1,
                archived: true,
                deleted: false,
                host_id: "local".into(),
                provider: "glm".into(),
                workspace_identity: None,
                model: Some("Flash".into()),
            },
        ];

        let sessions = ["ok", "deleted", "remote", "mismatch", "archived"]
            .into_iter()
            .map(|sid| TranscriptSessionRow {
                id: format!("sess_{sid}"),
                directory: Some(if sid == "mismatch" {
                    other_workspace.to_owned()
                } else {
                    workspace.to_owned()
                }),
                time_deleted: None,
            })
            .collect();

        let raw_messages = [
            ("sess_ok", "user", "visible", false),
            ("sess_ok", "user", "hidden", true),
            ("sess_ok", "assistant", "visible", false),
            ("sess_remote", "assistant", "visible", false),
        ];

        let mut messages = Vec::new();
        let mut parts = Vec::new();
        for (i, (sid, role, visibility, synthetic)) in raw_messages.into_iter().enumerate() {
            let idx = i as i64;
            messages.push(TranscriptMessageRow {
                id: i.to_string(),
                session_id: sid.into(),
                sequence: idx,
                time_created: idx,
                data: json!({
                    "role": role,
                    "semantics": {"uiVisibility": visibility},
                    "synthetic": synthetic,
                }),
            });
            parts.push(TranscriptPartRow {
                id: format!("{sid}{i}"),
                session_id: sid.into(),
                message_id: i.to_string(),
                sequence: 0,
                time_created: 0,
                data: json!({
                    "type": "text",
                    "text": format!("{role}{i}"),
                }),
            });
        }
        parts.push(TranscriptPartRow {
            id: "internal".into(),
            session_id: "sess_ok".into(),
            message_id: "0".into(),
            sequence: 1,
            time_created: 0,
            data: json!({
                "type": "text",
                "text": "private runtime context",
                "synthetic": true,
            }),
        });

        SavedHistorySnapshot {
            tasks,
            sessions,
            messages,
            parts,
            model_usage: None,
            revision: Some("rev-fixture-1234567890abcd".into()),
        }
    }

    #[test]
    fn only_matching_local_tasks_and_visible_messages_are_readable() {
        let snap = base_fixture("/fixture/work", "/fixture/another");
        let listing = snap.saved_sessions();
        assert!(listing.read_only);
        assert!(!listing.connected);
        assert!(!listing.capabilities.create);
        let listed: BTreeMap<String, bool> = listing
            .sessions
            .iter()
            .map(|s| (s.id.clone(), s.archived))
            .collect();
        assert_eq!(
            listed,
            BTreeMap::from([
                ("sess_ok".to_owned(), false),
                ("sess_archived".to_owned(), true),
            ])
        );

        let first = snap
            .saved_detail(
                "sess_ok",
                &SavedDetailOptions {
                    history_limit: Some(1),
                    ..Default::default()
                },
            )
            .unwrap();
        assert!(!first.session.runtime_known);
        assert!(!first.capabilities.send);
        assert_eq!(first.messages.len(), 1);
        assert_eq!(first.messages[0].id, "2");
        assert_eq!(first.messages[0].role, "assistant");
        assert_eq!(first.messages[0].text, "assistant2");
        assert_eq!(first.messages[0].timestamp, Some(2));
        assert!(first.history.has_more);

        let older = snap
            .saved_detail(
                "sess_ok",
                &SavedDetailOptions {
                    history_before: first.history.before.clone(),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(older.messages.len(), 1);
        assert_eq!(older.messages[0].id, "0");
        assert_eq!(older.messages[0].role, "user");
        assert_eq!(older.messages[0].text, "user0");
        assert!(!older.messages[0].text.contains("private runtime context"));
        assert!(!older.history.has_more);

        for sid in [
            "sess_mismatch",
            "sess_deleted",
            "sess_remote",
            "sess_missing",
        ] {
            assert_eq!(
                snap.saved_detail(sid, &SavedDetailOptions::default())
                    .unwrap_err(),
                SavedHistoryError::SessionNotFound
            );
        }
        assert_eq!(
            snap.saved_detail(
                "sess_ok",
                &SavedDetailOptions {
                    history_before: Some("3".into()),
                    ..Default::default()
                }
            )
            .unwrap_err(),
            SavedHistoryError::HistoryChanged
        );
    }

    #[test]
    fn sync_pages_native_anchored_tool_and_reasoning_parts_without_private_metadata() {
        let mut snap = base_fixture("/fixture/work", "/fixture/another");
        for m in &mut snap.messages {
            if m.id == "0" || m.id == "2" {
                m.data["anchor"] = json!({"turnId": "turn-a"});
            }
        }
        snap.messages.push(TranscriptMessageRow {
            id: "middle".into(),
            session_id: "sess_ok".into(),
            sequence: 1,
            time_created: 10,
            data: json!({
                "role": "assistant",
                "semantics": {"uiVisibility": "visible"},
                "anchor": {"turnId": "turn-a"},
                "finish": "tool-calls",
            }),
        });
        let raw_parts = [
            json!({"type": "reasoning", "text": "visible reasoning", "metadata": {"anthropic": {"private": "secret"}}}),
            json!({"type": "tool", "tool": "fixture-tool", "state": {"status": "completed", "input": {"value": "input"}, "output": "saved tool result", "metadata": {"private": "secret"}}}),
            json!({"type": "tool", "tool": "fixture-tool", "metadata": {"visibility": "model-only"}, "state": {"status": "completed", "output": "private tool result"}}),
            json!({"type": "reasoning", "synthetic": true, "text": "synthetic hidden reasoning"}),
        ];
        for (i, data) in raw_parts.into_iter().enumerate() {
            snap.parts.push(TranscriptPartRow {
                id: format!("part{i}"),
                session_id: "sess_ok".into(),
                message_id: "middle".into(),
                sequence: i as i64,
                time_created: 0,
                data,
            });
        }

        // Ordinary detail omits process-only message `middle`
        assert_eq!(
            snap.saved_detail("sess_ok", &SavedDetailOptions::default())
                .unwrap()
                .messages
                .len(),
            2
        );

        let sync_opts = SavedDetailOptions {
            history_sync: true,
            history_limit: Some(1),
            history_before: None,
        };
        let newest = snap.saved_detail("sess_ok", &sync_opts).unwrap();
        assert_eq!(
            newest.history.revision.as_deref(),
            Some("rev-fixture-1234567890abcd")
        );
        let source = snap
            .saved_detail(
                "sess_ok",
                &SavedDetailOptions {
                    history_before: newest.history.before.clone(),
                    ..sync_opts
                },
            )
            .unwrap();
        assert_eq!(
            source
                .messages
                .iter()
                .map(|m| m.kind.as_deref())
                .collect::<Vec<_>>(),
            vec![Some("reasoning"), Some("toolCall")]
        );
        assert!(source.history.has_more);
        assert_eq!(source.messages[0].text, "visible reasoning");
        assert_eq!(source.messages[0].turn_id.as_deref(), Some("turn-a"));
        assert_eq!(
            source.messages[1].tool_name.as_deref(),
            Some("fixture-tool")
        );
        assert!(source.messages[1].text.contains("saved tool result"));

        let serialized = serde_json::to_string(&source).unwrap();
        assert!(!serialized.contains("secret"));
        assert!(!serialized.contains("private tool result"));
        assert!(!serialized.contains("synthetic hidden reasoning"));
    }

    #[test]
    fn saved_prefix_and_new_user_message_enforce_exact_boundaries() {
        let mut snap = base_fixture("/fixture/work", "/fixture/another");
        let native = vec![json!({
            "visibility": "visible",
            "kind": "assistantText",
            "entityId": "2",
        })];
        assert_eq!(
            snap.saved_prefix("sess_ok", "/fixture/work", &native)
                .as_deref(),
            Some("2")
        );
        assert!(
            snap.saved_prefix("sess_ok", "/fixture/work-other", &native)
                .is_none()
        );
        assert!(
            snap.saved_prefix(
                "sess_ok",
                "/fixture/work",
                &[json!({"visibility": "visible", "kind": "assistantText", "entityId": "unknown"})]
            )
            .is_none()
        );

        let (title, after) = snap.send_boundary("sess_ok").unwrap();
        assert_eq!(title, "Saved");
        assert_eq!(after, 2);
        assert_eq!(
            snap.send_boundary("sess_archived").unwrap_err(),
            SavedHistoryError::UnopenedOrArchived
        );

        // Hidden, foreign, or out-of-window user messages never confirm a window send
        let started = 100_000;
        snap.messages.push(TranscriptMessageRow {
            id: "hidden".into(),
            session_id: "sess_ok".into(),
            sequence: 10,
            time_created: started + 5,
            data: json!({"role": "user", "semantics": {"uiVisibility": "hidden"}}),
        });
        snap.parts.push(TranscriptPartRow {
            id: "p-hidden".into(),
            session_id: "sess_ok".into(),
            message_id: "hidden".into(),
            sequence: 0,
            time_created: started + 5,
            data: json!({"type": "text", "text": "same native text"}),
        });
        snap.messages.push(TranscriptMessageRow {
            id: "too-late".into(),
            session_id: "sess_ok".into(),
            sequence: 12,
            time_created: started + 30_001,
            data: json!({"role": "user", "semantics": {"uiVisibility": "visible"}}),
        });
        snap.parts.push(TranscriptPartRow {
            id: "p-late".into(),
            session_id: "sess_ok".into(),
            message_id: "too-late".into(),
            sequence: 0,
            time_created: started + 30_001,
            data: json!({"type": "text", "text": "same native text"}),
        });
        assert_eq!(
            snap.new_user_message("sess_ok", after, started, "same native text")
                .unwrap(),
            None
        );

        // Exactly one visible user message confirms
        snap.messages.push(TranscriptMessageRow {
            id: "visible".into(),
            session_id: "sess_ok".into(),
            sequence: 11,
            time_created: started + 500,
            data: json!({"role": "user", "semantics": {"uiVisibility": "visible"}}),
        });
        snap.parts.push(TranscriptPartRow {
            id: "p-visible".into(),
            session_id: "sess_ok".into(),
            message_id: "visible".into(),
            sequence: 0,
            time_created: started + 500,
            data: json!({"type": "text", "text": "same native text"}),
        });
        assert_eq!(
            snap.new_user_message("sess_ok", after, started, "same native text")
                .unwrap()
                .as_deref(),
            Some("visible")
        );

        // Two visible user messages in the same window become ambiguous -> None
        snap.messages.push(TranscriptMessageRow {
            id: "visible-2".into(),
            session_id: "sess_ok".into(),
            sequence: 13,
            time_created: started + 600,
            data: json!({"role": "user", "semantics": {"uiVisibility": "visible"}}),
        });
        snap.parts.push(TranscriptPartRow {
            id: "p-visible-2".into(),
            session_id: "sess_ok".into(),
            message_id: "visible-2".into(),
            sequence: 0,
            time_created: started + 600,
            data: json!({"type": "text", "text": "same native text"}),
        });
        assert_eq!(
            snap.new_user_message("sess_ok", after, started, "same native text")
                .unwrap(),
            None
        );
    }

    #[test]
    fn indexed_chat_without_transcript_and_historical_reply_models_behave_equivalently() {
        let mut snap = base_fixture("/fixture/work", "/fixture/another");
        snap.sessions.retain(|s| s.id != "sess_ok");
        let detail = snap
            .saved_detail("sess_ok", &SavedDetailOptions::default())
            .unwrap();
        assert!(detail.messages.is_empty());
        assert!(detail.read_only);
        assert!(detail.session.index_only);
        assert!(!detail.capabilities.send);
        assert_eq!(snap.resume_workspace("sess_ok").unwrap(), "/fixture/work");

        // Cold tasks-only resume fallback
        assert_eq!(
            SavedHistorySnapshot::resume_workspace_from_tasks_only(&snap.tasks, "sess_ok").unwrap(),
            "/fixture/work"
        );
        for bad in [
            "sess_archived",
            "sess_remote",
            "sess_deleted",
            "sess_missing",
        ] {
            assert!(
                SavedHistorySnapshot::resume_workspace_from_tasks_only(&snap.tasks, bad).is_err(),
                "{bad}"
            );
        }

        // Historical reply models in saved_detail
        let mut full = base_fixture("/fixture/work", "/fixture/another");
        full.messages[0].data["modelSelection"] =
            json!({"modelId": "requested", "options": {"reasoningLevel": "high"}});
        full.messages[2].data["modelId"] = json!("previous");
        full.messages[2].data["parentID"] = json!("0");
        full.messages[2].data["anchor"] = json!({"turnId": "turn-a"});
        full.model_usage = Some(vec![
            ModelUsageRecord {
                session_id: "sess_ok".into(),
                turn_id: Some("turn-a".into()),
                assistant_message_id: "2".into(),
                model_id: Some("older".into()),
                variant: Some("medium".into()),
                status: Some("completed".into()),
                completed_at: Some(1),
                attempt_index: Some(0),
            },
            ModelUsageRecord {
                session_id: "sess_ok".into(),
                turn_id: Some("turn-a".into()),
                assistant_message_id: "2".into(),
                model_id: Some("Flash".into()),
                variant: Some("low".into()),
                status: Some("completed".into()),
                completed_at: Some(2),
                attempt_index: Some(1),
            },
        ]);
        let live_models = full.native_reply_models("sess_ok", "/fixture/work", &["2".into()]);
        assert_eq!(live_models["2"].model, "Flash");
        assert_eq!(live_models["2"].effort.as_deref(), Some("low"));
        assert!(
            full.native_reply_models("sess_ok", "/fixture/wrong", &["2".into()])
                .is_empty()
        );

        let reply = full
            .saved_detail("sess_ok", &SavedDetailOptions::default())
            .unwrap()
            .messages
            .into_iter()
            .find(|m| m.role == "assistant")
            .unwrap();
        assert_eq!(reply.model.as_deref(), Some("Flash"));
        assert_eq!(reply.effort.as_deref(), Some("low"));
    }

    #[test]
    fn database_paths_and_native_image_artifacts_enforce_regular_files_and_membership() {
        let tree = TempTree::new("history-fs");
        let home = tree.root.join("v2");
        fs::create_dir_all(&home).unwrap();
        let cli_db_dir = tree.root.join("cli/db");
        fs::create_dir_all(&cli_db_dir).unwrap();

        // Missing databases return Ok(None) without creating files
        assert_eq!(verify_history_paths(&home).unwrap(), None);
        assert!(!home.join("tasks-index.sqlite").exists());

        fs::write(home.join("tasks-index.sqlite"), b"sqlite-fixture").unwrap();
        fs::write(cli_db_dir.join("db.sqlite"), b"sqlite-fixture").unwrap();
        assert!(verify_history_paths(&home).unwrap().is_some());
        assert!(verify_index_only_path(&home).unwrap().is_some());

        // Wrong home folder name is ignored
        let non_v2 = tree.root.join("v1");
        fs::create_dir_all(&non_v2).unwrap();
        assert_eq!(verify_history_paths(&non_v2).unwrap(), None);

        // Native image artifact verification
        let sid = "sess_00000000-0000-4000-a000-000000000001";
        let artifact = "tool-result-00000000-0000-4000-a000-000000000002";
        let command = "00000000-0000-4000-a000-000000000003";
        let work = tree.root.join("project");
        fs::create_dir_all(&work).unwrap();
        let work_str = work.to_string_lossy().into_owned();
        let png = STANDARD
            .decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+nmfkAAAAASUVORK5CYII=")
            .unwrap();
        let reference = format!("zcode-artifact://{sid}/{artifact}");
        let meta = json!({
            "fileName": "icon.png",
            "mime": "image/png",
            "bytes": png.len(),
            "ref": reference,
        });

        let mut snap = SavedHistorySnapshot {
            tasks: vec![TaskIndexRow {
                task_id: sid.into(),
                title: "Chat".into(),
                workspace_path: Some(work_str.clone()),
                updated_at: 1,
                archived: false,
                deleted: false,
                host_id: "local".into(),
                provider: "glm".into(),
                workspace_identity: None,
                model: Some("model".into()),
            }],
            sessions: vec![TranscriptSessionRow {
                id: sid.into(),
                directory: Some(work_str),
                time_deleted: None,
            }],
            messages: vec![TranscriptMessageRow {
                id: "m".into(),
                session_id: sid.into(),
                sequence: 1,
                time_created: 1,
                data: json!({
                    "role": "user",
                    "semantics": {"uiVisibility": "visible"},
                    "metadata": {
                        "conversationInputIntent": {
                            "sourceCommandId": command,
                            "attachments": [meta]
                        }
                    }
                }),
            }],
            parts: vec![TranscriptPartRow {
                id: "p".into(),
                session_id: sid.into(),
                message_id: "m".into(),
                sequence: 1,
                time_created: 1,
                data: json!({
                    "type": "file",
                    "url": reference,
                    "mime": "image/png",
                }),
            }],
            model_usage: None,
            revision: None,
        };

        let artifact_file = tree
            .root
            .join("cli/artifacts")
            .join(sid)
            .join(format!("prompt-attachment-upload-staging-{artifact}.txt"));
        fs::create_dir_all(artifact_file.parent().unwrap()).unwrap();
        let encoded_png = STANDARD.encode(&png);
        fs::write(
            &artifact_file,
            format!("data:image/png;base64,{encoded_png}"),
        )
        .unwrap();

        let detail = snap
            .saved_detail(sid, &SavedDetailOptions::default())
            .unwrap();
        assert_eq!(detail.messages.len(), 1);
        assert_eq!(detail.messages[0].text, "");
        let source = detail.messages[0].attachments.as_ref().unwrap()[0]
            .native_image
            .as_ref()
            .unwrap()
            .clone();

        let (mime, b64) = snap.read_native_image(&home, sid, &source).unwrap();
        assert_eq!(mime, "image/png");
        assert_eq!(STANDARD.decode(b64).unwrap(), png);

        // Cross-session read rejected
        assert_eq!(
            snap.read_native_image(&home, "sess_00000000-0000-4000-a000-000000000099", &source)
                .unwrap_err(),
            SavedHistoryError::InvalidImageReference
        );

        // Deleting the part revokes image membership immediately
        snap.parts.clear();
        assert_eq!(
            snap.read_native_image(&home, sid, &source).unwrap_err(),
            SavedHistoryError::ImageNotInSession
        );
    }

    #[cfg(windows)]
    #[test]
    fn windows_verbatim_extended_path_matches_same_native_directory() {
        let tree = TempTree::new("win-cwd");
        let canonical = tree.root.canonicalize().unwrap();
        let plain = strip_windows_verbatim(&canonical.to_string_lossy()).to_owned();
        let verbatim = format!(r"\\?\{plain}");
        assert!(same_cwd(Some(&plain), Some(&verbatim)));

        let snap = base_fixture(&plain, &verbatim);
        let mut snap = snap;
        // Update sess_ok transcript directory to verbatim path
        snap.sessions[0].directory = Some(verbatim);
        let detail = snap
            .saved_detail("sess_ok", &SavedDetailOptions::default())
            .unwrap();
        assert_eq!(detail.session.cwd, plain);
    }
}
