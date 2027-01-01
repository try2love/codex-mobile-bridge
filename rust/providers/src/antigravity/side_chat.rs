//! Only the App's side-question annotation can name a conversation as a side
//! chat. Ordinary forks and subagents share parent fields with side questions.
use super::{NativeSession, Session, Store, annotation, database, gateway_id, local_path};
use anyhow::{Context, Result, ensure};
use bridge_domain::AntigravityModel;
use bridge_platform::{LocalDirectoryIdentity, verified_path::directory_identity};
use serde_json::{Value, json};
use std::path::Path;
use uuid::Uuid;

const ROOT: &str = "CORTEX_TRAJECTORY_TYPE_CASCADE";
pub(super) const CHILD: &str = "CORTEX_TRAJECTORY_TYPE_SIDE_QUESTION";

#[derive(Clone)]
pub struct SideChat {
    pub(super) parent: String,
    child: String,
    id: String,
    title: String,
    steps: u64,
    project: LocalDirectoryIdentity,
}

pub struct SideQuestion {
    parent: String,
    child: Uuid,
    project: LocalDirectoryIdentity,
}

impl SideQuestion {
    pub fn id(&self) -> Uuid {
        Uuid::parse_str(&gateway_id("app", &self.child.to_string())).expect("derived UUID")
    }
}

impl SideChat {
    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn entry(&self) -> Value {
        json!({"host":"local", "id":self.id,"title":self.title})
    }

    pub(super) fn session(&self, store: &Store) -> Result<Session> {
        let parent_id = gateway_id("app", &self.parent);
        let mut row = store.target(&parent_id)?;
        ensure!(
            row.cid == self.parent && project(&row, None).as_ref() == Some(&self.project),
            "侧聊项目已变化"
        );
        let (_, archived) = annotation::read(&row.root, &self.child)?;
        ensure!(archived != Some(true), "原生侧聊已归档");
        let summary = row.summary.as_object_mut().context("主会话摘要无效")?;
        summary.insert(
            "sideChatParent".into(),
            json!({"id":parent_id,"title":summary["title"]}),
        );
        summary.insert("id".into(), json!(self.id));
        summary.insert("title".into(), json!(self.title));
        summary.insert("stepCount".into(), json!(self.steps));
        summary["capabilities"]["tasks"] = json!(false);
        summary.remove("lastUserInputAt");
        summary.remove("lastUserInputStepIndex");
        row.cid = self.child.clone();
        Ok(row)
    }
}

impl Store {
    pub fn with_side_chat(mut self, side: Option<SideChat>) -> Self {
        self.side = side;
        self
    }
}

pub(super) fn project(item: &Session, parent: Option<&str>) -> Option<LocalDirectoryIdentity> {
    if item.summary["surfaceDirKey"] != "app"
        || item.summary["backend"] != "app"
        || item.summary["archived"] != false
    {
        return None;
    }
    let cwd = Path::new(item.summary["cwd"].as_str()?);
    if !cwd.is_absolute() || cwd.parent().is_none() {
        return None;
    }
    let raw:String=database(&item.root).ok()?.query_row(
        "SELECT workspace_uris FROM conversation_summaries WHERE conversation_id=?1 AND length(workspace_uris)<=16384",
        [parent.unwrap_or(&item.cid)],|r|r.get(0)).ok()?;
    let uris: Vec<String> = serde_json::from_str(&raw).ok()?;
    let [uri] = uris.as_slice() else { return None };
    let path = local_path(uri)?;
    if path != cwd {
        return None;
    }
    directory_identity(&path).ok()
}

fn workspace(meta: &Value, project: &LocalDirectoryIdentity) -> bool {
    let mut found = false;
    for key in ["workspaceUris", "workspaces"] {
        let Some(values) = meta.get(key) else {
            continue;
        };
        let Some(rows) = values.as_array() else {
            return false;
        };
        let [row] = rows.as_slice() else { return false };
        let uri = if key == "workspaces" {
            &row["workspaceFolderAbsoluteUri"]
        } else {
            row
        };
        let Some(path) = uri.as_str().and_then(local_path) else {
            return false;
        };
        if directory_identity(&path).ok().as_ref() != Some(project) {
            return false;
        }
        found = true;
    }
    found && meta.get("workspace_uris").is_none()
}

// The summary and StartCascade response can repeat workspace declarations
// outside the trajectory metadata. A second declaration must agree as well.
fn consistent_workspace(value: &Value, project: &LocalDirectoryIdentity) -> bool {
    if value.get("workspaceUris").is_some() || value.get("workspaces").is_some() {
        return workspace(value, project);
    }
    value.get("workspace_uris").is_none()
}

fn valid(summary: &Value, kind: &str, project: &LocalDirectoryIdentity) -> bool {
    summary["trajectoryType"] == kind
        && summary["annotations"]["archived"] != true
        && summary["killed"] != true
        && summary["stepCount"].as_u64().is_some_and(|n| n > 0)
        && summary["trajectoryId"]
            .as_str()
            .is_some_and(|id| !id.is_empty())
        && summary["forkParentConversationId"].is_null()
        && consistent_workspace(summary, project)
        && workspace(&summary["trajectoryMetadata"], project)
}

fn matches_parent(metadata: &Value, parent: &str) -> bool {
    metadata.get("parentCascadeId").is_none()
        && metadata.get("rootCascadeId").is_none()
        && ["parentConversationId", "rootConversationId"]
            .iter()
            .all(|key| metadata.get(*key).is_none_or(|id| id == parent))
}

fn children(
    result: &Value,
    parent: &str,
    project: &LocalDirectoryIdentity,
) -> Option<Vec<SideChat>> {
    let rows = result["trajectorySummaries"].as_object()?;
    let root = rows.get(parent)?;
    let meta = &root["trajectoryMetadata"];
    if !valid(root, ROOT, project)
        || !meta["parentConversationId"].is_null()
        || !matches_parent(meta, parent)
    {
        return None;
    }
    let mut claims = std::collections::HashMap::new();
    for (owner, row) in rows {
        if let Some(list) = row["annotations"].get("sideQuestionCascadeIds") {
            let ids = list.as_array()?;
            if ids.len() > 256 {
                return None;
            }
            for id in ids {
                let child = id.as_str()?;
                if child == parent {
                    return None;
                }
                claims
                    .entry(child)
                    .and_modify(|owner| *owner = None)
                    .or_insert(Some(owner.as_str()));
            }
        }
    }
    let mut result = Vec::new();
    for id in root["annotations"]["sideQuestionCascadeIds"]
        .as_array()
        .into_iter()
        .flatten()
    {
        let child = id.as_str()?;
        let Some(row) = rows.get(child) else { continue };
        if claims.get(child) != Some(&Some(parent))
            || !Uuid::parse_str(child).is_ok_and(|id| !id.is_nil() && id.to_string() == child)
            || !valid(row, CHILD, project)
            || !matches_parent(&row["trajectoryMetadata"], parent)
        {
            continue;
        }
        let title = root["annotations"]["sideQuestionTitles"][child]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.chars().any(char::is_control))
            .unwrap_or("侧边聊天");
        result.push(SideChat {
            parent: parent.into(),
            child: child.into(),
            id: gateway_id("app", child),
            title: title.chars().take(160).collect(),
            steps: row["stepCount"].as_u64()?,
            project: project.clone(),
        });
    }
    Some(result)
}

impl NativeSession {
    pub(super) fn side_chats(&self, result: &Value) -> Result<Option<Vec<SideChat>>> {
        if let Some(parent) = &self.side_parent {
            let project = self.side_project.as_ref().context("缺少主项目")?;
            ensure!(
                children(result, parent, project)
                    .is_some_and(|rows| rows.iter().any(|s| s.child == self.native_id)),
                "侧聊归属已变化"
            );
            return Ok(None);
        }
        ensure!(
            result["trajectorySummaries"][&self.native_id]["trajectoryType"] != CHILD,
            "侧聊需要从原生主会话接入"
        );
        Ok(self
            .side_project
            .as_ref()
            .and_then(|project| children(result, &self.native_id, project)))
    }

    pub async fn start_side_question(&self) -> Result<SideQuestion> {
        ensure!(self.side_parent.is_none() && self.controllable());
        let project = self.side_project.as_ref().context("没有可核验的原生项目")?;
        let child = Uuid::new_v4();
        let reply = self
            .rpc(
                "StartCascade",
                json!({"cascadeId":child,"source":"CORTEX_TRAJECTORY_SOURCE_CASCADE_CLIENT",
            "trajectoryType":CHILD,"baseTrajectoryIdentifier":{"cascadeId":self.native_id}}),
            )
            .await?;
        ensure!(reply["cascadeId"] == child.to_string() && consistent_workspace(&reply, project));
        if let Some(info) = reply.get("projectEnvInfo") {
            ensure!(info.is_object() && consistent_workspace(info, project));
        }
        let result = self
            .rpc("GetCascadeTrajectory", json!({"cascadeId":child}))
            .await?;
        let trajectory = &result["trajectory"];
        let refs = trajectory["parentReferences"]
            .as_array()
            .context("缺少原生父轨迹")?;
        ensure!(
            trajectory["cascadeId"] == child.to_string()
                && trajectory["trajectoryType"] == CHILD
                && refs.len() == 1
                && refs[0]["conversationId"] == self.native_id
                && refs[0]["trajectoryType"] == ROOT
                && matches_parent(&trajectory["metadata"], &self.native_id)
                && workspace(&trajectory["metadata"], project),
            "新轨迹未确认原生侧聊归属"
        );
        Ok(SideQuestion {
            parent: self.native_id.clone(),
            child,
            project: project.clone(),
        })
    }

    pub async fn send_side_question(
        &self,
        question: &SideQuestion,
        text: &str,
        model: Option<&AntigravityModel>,
    ) -> Result<()> {
        ensure!(
            self.native_id == question.parent
                && self.side_project.as_ref() == Some(&question.project)
        );
        let mut body = json!({"cascadeId":question.child,"items":[{"text":text}]});
        if let Some(model) = model {
            body["cascadeConfig"] =
                json!({"plannerConfig":{"requestedModel":{"model":model.native}}});
        }
        self.rpc("SendUserCascadeMessage", body).await.map(drop)
    }
}
