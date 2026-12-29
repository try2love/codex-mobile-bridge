//! An approval belongs to a particular native step. Reconstruct both the card
//! and its permitted replies from the current trajectory on every operation.
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

pub struct Observation {
    pub active: bool,
    pub requests: Vec<Interaction>,
    pub can_send: bool,
    pub user_turn: Option<[u8; 32]>,
    pub(super) head: Option<(u64, u64, i64)>,
    run: [u8; 32],
    trajectory: String,
}

pub struct Interaction {
    pub card: Value,
    address: [u8; 32],
    revision: [u8; 32],
    owner: String,
    surface: String,
    cascade: String,
    trajectory: String,
    index: u32,
    kind: &'static str,
}

fn digest(value: impl serde::Serialize) -> [u8; 32] {
    Sha256::digest(serde_json::to_vec(&value).unwrap()).into()
}

fn list<'a>(value: &'a Value, key: &str) -> Result<&'a [Value]> {
    match value.get(key) {
        None => Ok(&[]),
        Some(Value::Array(rows)) if rows.len() <= 256 => Ok(rows),
        _ => bail!("原生交互列表无效"),
    }
}

fn identifier(value: &Value) -> Option<&str> {
    value.as_str().filter(|s| {
        !s.is_empty()
            && s.len() <= 128
            && s.bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
    })
}

fn label(value: &Value) -> Option<&str> {
    value
        .as_str()
        .filter(|s| !s.trim().is_empty() && s.len() <= 16384 && !s.contains('\0'))
}

fn belongs(summary: &Value, id: &str) -> bool {
    let meta = &summary["trajectoryMetadata"];
    [
        "rootCascadeId",
        "rootConversationId",
        "parentCascadeId",
        "parentConversationId",
    ]
    .iter()
    .any(|key| meta[key] == id)
}

impl Observation {
    pub(super) fn from_native(result: &Value, surface: &str, owner: &str) -> Result<Self> {
        let summaries = result["trajectorySummaries"]
            .as_object()
            .context("缺少轨迹")?;
        let root = summaries.get(owner).context("原生会话不可用")?;
        let trajectory = identifier(&root["trajectoryId"]).context("缺少原生轨迹标识")?;
        ensure!(root["annotations"]["archived"] != true);
        let mut active = false;
        let mut requests = BTreeMap::new();
        for (cid, summary) in summaries {
            if cid != owner && !belongs(summary, owner) {
                continue;
            }
            let waiting = list(summary, "waitingSteps")?;
            let children = list(summary, "subagentWaitingSteps")?;
            let status = summary["status"].as_str().context("未知运行状态")?;
            ensure!(matches!(
                status,
                "CASCADE_RUN_STATUS_IDLE"
                    | "CASCADE_RUN_STATUS_RUNNING"
                    | "CASCADE_RUN_STATUS_BUSY"
            ));
            for flag in [
                "notFullyIdle",
                "hasActiveChildren",
                "hasRunningSubagents",
                "fullyIdle",
            ] {
                ensure!(summary.get(flag).is_none_or(Value::is_boolean));
            }
            ensure!(summary.get("backgroundTaskCount").is_none_or(Value::is_u64));
            active |= status != "CASCADE_RUN_STATUS_IDLE"
                || summary["fullyIdle"] == false
                || !waiting.is_empty()
                || !children.is_empty()
                || ["notFullyIdle", "hasActiveChildren", "hasRunningSubagents"]
                    .iter()
                    .any(|key| summary[key] == true)
                || summary["backgroundTaskCount"]
                    .as_u64()
                    .is_some_and(|count| count > 0);
            for (entry, child) in waiting
                .iter()
                .map(|v| (v, false))
                .chain(children.iter().map(|v| (v, true)))
            {
                let (cascade, tid) = if child {
                    let Some(sub) = identifier(&entry["subagentCascadeId"])
                        .or_else(|| identifier(&entry["subagentConversationId"]))
                    else {
                        continue;
                    };
                    let Some(tid) = identifier(&entry["subagentTrajectoryId"]) else {
                        continue;
                    };
                    if let Some(other) = summaries.get(sub)
                        && (other["trajectoryId"] != tid || !belongs(other, cid))
                    {
                        continue;
                    }
                    (sub, tid)
                } else {
                    let Some(tid) = identifier(&summary["trajectoryId"]) else {
                        continue;
                    };
                    if entry.get("trajectoryId").is_some_and(|value| value != tid) {
                        continue;
                    }
                    (cid.as_str(), tid)
                };
                let Some(index) = entry["stepIndex"]
                    .as_u64()
                    .and_then(|n| u32::try_from(n).ok())
                else {
                    continue;
                };
                let step = &entry["step"];
                if step
                    .get("status")
                    .is_some_and(|s| s != "CORTEX_STEP_STATUS_WAITING")
                {
                    continue;
                }
                let Some((kind, mut card)) = card(step) else {
                    continue;
                };
                if cascade != owner {
                    card["tool"] = json!(format!("子智能体 · {}", card["tool"].as_str().unwrap()));
                }
                let address = digest((surface, cascade, tid, index));
                let revision = digest((address, owner, step));
                if let Some(previous) = requests.get(&address) {
                    let previous: &Interaction = previous;
                    ensure!(previous.revision == revision, "原生交互信息冲突");
                    continue;
                }
                ensure!(requests.len() < 64, "原生交互过多");
                requests.insert(
                    address,
                    Interaction {
                        address,
                        revision,
                        owner: owner.into(),
                        surface: surface.into(),
                        cascade: cascade.into(),
                        trajectory: tid.into(),
                        index,
                        kind,
                        card,
                    },
                );
            }
        }
        let run = digest((
            surface,
            owner,
            trajectory,
            &root["stepCount"],
            &root["lastUserInputTime"],
            &root["lastUserInputStepIndex"],
        ));
        Ok(Self {
            active,
            head: super::clock::native_head(root),
            // Tool progress changes stepCount within a single user turn.
            user_turn: (root["stepCount"].is_u64()
                && (root["lastUserInputStepIndex"].is_u64()
                    || label(&root["lastUserInputTime"]).is_some()))
            .then(|| {
                digest((
                    surface,
                    owner,
                    trajectory,
                    &root["lastUserInputTime"],
                    &root["lastUserInputStepIndex"],
                ))
            }),
            can_send: !active && root["stepCount"].is_u64(),
            run,
            trajectory: trajectory.to_string(),
            requests: requests.into_values().collect(),
        })
    }

    pub fn stop_id(&self, binding: Uuid) -> String {
        hex::encode(digest((binding, self.run)))
    }
    pub fn stop_target(&self, account: &str) -> [u8; 32] {
        digest(("stop", account, self.run))
    }
    pub fn send_target(&self, account: &str) -> [u8; 32] {
        digest(("send", account, self.run))
    }
    pub fn same_trajectory(&self, other: &Self) -> bool {
        self.trajectory == other.trajectory
    }
}

fn card(step: &Value) -> Option<(&'static str, Value)> {
    let requested = &step["requestedInteraction"];
    let kind = if let Some(requested) = requested.as_object() {
        if requested.len() != 1 {
            return None;
        }
        let (name, spec) = requested.iter().next()?;
        if !spec.is_object() {
            return None;
        }
        name.as_str()
    } else if step.get("requestedInteraction").is_none() && step["runCommand"].is_object() {
        "runCommand"
    } else {
        return None;
    };
    let mut decisions = vec![json!({"id":"accept","label":"允许本次"})];
    let (kind, title, input) = match kind {
        "runCommand" => {
            let rc = &step["runCommand"];
            let command = ["proposedCommandLine", "commandLine", "command"]
                .iter()
                .find_map(|key| label(&rc[key]))?;
            let mut input = json!({"command":command});
            if let Some(cwd) = label(&rc["cwd"]) {
                input["cwd"] = json!(cwd);
            }
            ("runCommand", "执行终端命令", input)
        }
        "filePermission" | "permission" => {
            let spec = &requested[kind];
            let filter = list(spec, "approvalScopeFilter").ok()?;
            if !filter.iter().all(Value::is_string) {
                return None;
            }
            decisions = vec![json!({"id":"accept_once","label":"允许本次"})];
            if filter.is_empty() || filter.iter().any(|v| v == "PERMISSION_SCOPE_CONVERSATION") {
                decisions.push(json!({"id":"accept_conversation","label":"本会话允许"}));
            }
            if kind == "filePermission" {
                let path = label(&spec["absolutePathUri"]).or_else(|| {
                    label(&step["codeAction"]["filePermissionRequest"]["absolutePathUri"])
                })?;
                (
                    "filePermission",
                    "文件访问权限",
                    json!({"path":path,"directory":spec["isDirectory"]==true,"reason":label(&spec["blockReason"])}),
                )
            } else {
                if filter.iter().any(|v| v == "PERMISSION_SCOPE_WORKSPACE") {
                    decisions.push(json!({"id":"accept_workspace","label":"本工作区允许"}));
                }
                let resource = &spec["resource"];
                (
                    "permission",
                    "操作权限确认",
                    json!({"action":label(&resource["action"] )?,"target":label(&resource["target"] )?,"reason":label(&spec["actionDescription"]).or_else(||label(&spec["reason"]))}),
                )
            }
        }
        "openBrowserUrl" => (
            "openBrowserUrl",
            "开启网页确认",
            json!({"url":label(&step[kind]["url"])?}),
        ),
        "readUrlContent" => (
            "readUrlContent",
            "读取网页确认",
            json!({"url":label(&step[kind]["url"])?}),
        ),
        "askQuestion" => {
            let questions = requested[kind]
                .get("questions")
                .or_else(|| step[kind].get("questions"))?
                .as_array()?;
            if questions.is_empty() || questions.len() > 32 {
                return None;
            }
            let mut items = Vec::new();
            for (index, question) in questions.iter().enumerate() {
                let mut options = Vec::new();
                let mut ids = BTreeSet::new();
                let mut labels = BTreeSet::new();
                for (i, opt) in list(question, "options").ok()?.iter().enumerate() {
                    let id = label(&opt["id"]).map_or_else(|| (i + 1).to_string(), String::from);
                    let title = label(&opt["text"]).unwrap_or(&id);
                    if !ids.insert(id.clone()) || !labels.insert(title.to_string()) {
                        return None;
                    }
                    options.push(json!({"id":id,"label":title}));
                }
                items.push(json!({"id":index.to_string(),"question":label(&question["question"])?,"multiSelect":question["isMultiSelect"]==true,"canSkip":true,"options":options}));
            }
            return Some((
                "askQuestion",
                json!({"tool":"提问","needsInput":true,"canCancel":true,"cancelLabel":"取消","exclusiveWriteIn":true,"input":{"questions":items}}),
            ));
        }
        _ => return None,
    };
    decisions.push(json!({"id":"decline","label":"拒绝"}));
    Some((
        kind,
        json!({"tool":title,"input":input,"needsInput":false,"decisions":decisions}),
    ))
}

impl Interaction {
    pub fn id(&self, binding: Uuid) -> String {
        format!("agy-wait:{}", hex::encode(digest((binding, self.revision))))
    }
    pub fn target(&self, account: &str) -> [u8; 32] {
        digest(("respond", account, self.address))
    }

    fn answers(&self, decision: &str, answers: &Value) -> Result<Value> {
        if decision == "decline" && answers.is_null() {
            return Ok(json!({"cancelled":true}));
        }
        let questions = list(&self.card["input"], "questions")?;
        ensure!(
            decision == "accept"
                && answers
                    .as_object()
                    .is_some_and(|a| a.len() == questions.len())
        );
        let mut responses = Vec::new();
        for question in questions {
            let key = question["id"].as_str().unwrap();
            let answer = &answers[key];
            let options = list(question, "options")?;
            let native_options = options
                .iter()
                .map(|opt| json!({"id":opt["id"],"text":opt["label"]}))
                .collect::<Vec<_>>();
            let mut response = json!({"question":question["question"],"options":native_options});
            if question["multiSelect"] == true {
                response["isMultiSelect"] = json!(true);
            }
            let values = list(answer, "answers")?;
            if answer["skipped"] == true {
                ensure!(values.is_empty());
                response["skipped"] = json!(true);
            } else {
                ensure!(
                    !values.is_empty() && (values.len() == 1 || question["multiSelect"] == true)
                );
                let mut ids = Vec::new();
                for value in values {
                    let value = label(value).context("问题答案无效")?;
                    if let Some(option) = options
                        .iter()
                        .find(|opt| opt["label"] == value)
                        .or_else(|| options.iter().find(|opt| opt["id"] == value))
                    {
                        ensure!(!ids.contains(&option["id"]));
                        ids.push(option["id"].clone());
                    } else {
                        ensure!(values.len() == 1);
                        response["writeInResponse"] = json!(value);
                    }
                }
                if !ids.is_empty() {
                    response["selectedOptionIds"] = json!(ids);
                }
            }
            responses.push(response);
        }
        Ok(json!({"cancelled":false,"responses":responses}))
    }

    pub fn validate(&self, decision: &str, answers: &Value) -> Result<()> {
        if self.kind == "askQuestion" {
            return self.answers(decision, answers).map(drop);
        }
        ensure!(
            answers.is_null()
                && list(&self.card, "decisions")?
                    .iter()
                    .any(|option| option["id"] == decision),
            "无效的审批范围"
        );
        Ok(())
    }

    pub(super) fn response(
        &self,
        surface: &str,
        owner: &str,
        decision: &str,
        answers: &Value,
    ) -> Result<Value> {
        ensure!(surface == self.surface && owner == self.owner);
        self.validate(decision, answers)?;
        let allow = decision != "decline";
        let input = &self.card["input"];
        let data = match self.kind {
            "runCommand" => {
                json!({"confirm":allow,"proposedCommandLine":input["command"],"submittedCommandLine":input["command"]})
            }
            "permission" | "filePermission" => {
                let scope = match decision {
                    "accept_conversation" => "PERMISSION_SCOPE_CONVERSATION",
                    "accept_workspace" => "PERMISSION_SCOPE_WORKSPACE",
                    _ => "PERMISSION_SCOPE_ONCE",
                };
                let mut permission = json!({"allow":allow,"scope":scope});
                if self.kind == "filePermission" {
                    permission["absolutePathUri"] = input["path"].clone();
                }
                permission
            }
            "askQuestion" => self.answers(decision, answers)?,
            _ => json!({"confirm":allow}),
        };
        Ok(
            json!({"cascadeId":self.cascade,"interaction":{"trajectoryId":self.trajectory,"stepIndex":self.index,(self.kind):data}}),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn observe(step: Value) -> Result<Observation> {
        let child = json!({"trajectoryId":"child-run","trajectoryMetadata":{"parentCascadeId":"root"},
            "status":"CASCADE_RUN_STATUS_IDLE","waitingSteps":[{"stepIndex":7,"step":step}]});
        let parent = json!({"trajectoryId":"root-run","status":"CASCADE_RUN_STATUS_IDLE",
            "subagentWaitingSteps":[{"subagentCascadeId":"child","subagentTrajectoryId":"child-run","stepIndex":7,"step":step}]});
        Observation::from_native(
            &json!({"trajectorySummaries":{"child":child,"root":parent}}),
            "app",
            "root",
        )
    }

    #[test]
    fn child_is_shown_once_and_cannot_escalate_permission_scope() -> Result<()> {
        let state = observe(
            json!({"requestedInteraction":{"permission":{"resource":{"action":"read","target":"fixture"},"approvalScopeFilter":["PERMISSION_SCOPE_ONCE"]}}}),
        )?;
        assert!(state.active);
        assert_eq!(state.requests.len(), 1);
        let request = &state.requests[0];
        for decision in [
            "accept_conversation",
            "accept_workspace",
            "accept_global",
            "accept",
        ] {
            assert!(request.validate(decision, &Value::Null).is_err());
        }
        let answer = request.response("app", "root", "accept_once", &Value::Null)?;
        assert_eq!(answer["cascadeId"], "child");
        assert_eq!(answer["interaction"]["trajectoryId"], "child-run");
        assert_eq!(
            answer["interaction"]["permission"]["scope"],
            "PERMISSION_SCOPE_ONCE"
        );
        assert!(
            request
                .response("cli", "root", "decline", &Value::Null)
                .is_err()
        );
        assert!(
            request
                .response("app", "other", "decline", &Value::Null)
                .is_err()
        );
        assert_ne!(request.id(Uuid::new_v4()), request.id(Uuid::new_v4()));
        Ok(())
    }

    #[test]
    fn questions_keep_skip_cancellation_selection_and_write_in_distinct() -> Result<()> {
        let state = observe(json!({"requestedInteraction":{"askQuestion":{"questions":[
            {"question":"Select","options":[{"id":"one","text":"First"}]},
            {"question":"Other"},{"question":"Skip"}]}}}))?;
        let request = &state.requests[0];
        let mut answers =
            json!({"0":{"answers":["First"]},"1":{"answers":["free text"]},"2":{"skipped":true}});
        let reply = request.response("app", "root", "accept", &answers)?;
        let responses = &reply["interaction"]["askQuestion"]["responses"];
        assert_eq!(responses[0]["selectedOptionIds"], json!(["one"]));
        assert_eq!(responses[1]["writeInResponse"], "free text");
        assert_eq!(responses[2]["skipped"], true);
        answers["0"]["answers"] = json!(["First", "other"]);
        assert!(request.validate("accept", &answers).is_err());
        assert!(request.validate("accept", &Value::Null).is_err());
        assert_eq!(
            request.response("app", "root", "decline", &Value::Null)?["interaction"]["askQuestion"]
                ["cancelled"],
            true
        );
        Ok(())
    }
}
