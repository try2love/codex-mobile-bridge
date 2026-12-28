use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, HashSet};
use uuid::Uuid;

const MAX_PENDING: usize = 16;
const MAX_INPUT_BYTES: usize = 64 * 1024;
const MAX_NATIVE_REQUESTS: usize = 4096;

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ClaudeApproval {
    pub id: Uuid,
    tool: String,
    input: Value,
    needs_input: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ClaudeApprovalResponse {
    request_id: Uuid,
    decision: Decision,
    #[serde(default)]
    answers: Option<BTreeMap<String, Answer>>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Decision {
    Accept,
    Decline,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Answer {
    answers: Vec<String>,
}

struct Pending {
    native_id: String,
    approval: ClaudeApproval,
}

#[derive(Default)]
pub(crate) struct Approvals {
    pending: Vec<Pending>,
    seen: HashSet<String>,
}

impl Approvals {
    pub fn insert(&mut self, event: &Value) -> bool {
        let request = &event["request"];
        let Some(id) = event["request_id"].as_str().filter(|s| valid_name(s)) else {
            return false;
        };
        let Some(tool) = request["tool_name"].as_str().filter(|s| valid_name(s)) else {
            return false;
        };
        if request["subtype"] != "can_use_tool"
            || self.pending.len() >= MAX_PENDING
            || self.seen.len() >= MAX_NATIVE_REQUESTS
            || !self.seen.insert(id.to_owned())
        {
            return false;
        }
        // Malformed or oversized input may be declined but must never be
        // replaced by an empty object and authorized.
        let input = &request["input"];
        let input = if input.is_object()
            && serde_json::to_vec(input).is_ok_and(|data| data.len() <= MAX_INPUT_BYTES)
        {
            input.clone()
        } else {
            Value::Null
        };
        self.pending.push(Pending {
            native_id: id.to_owned(),
            approval: ClaudeApproval {
                id: Uuid::new_v4(),
                tool: tool.to_owned(),
                input,
                needs_input: tool == "AskUserQuestion",
            },
        });
        true
    }

    pub fn snapshot(&self) -> Vec<ClaudeApproval> {
        self.pending
            .iter()
            .map(|row| row.approval.clone())
            .collect()
    }

    pub fn is_empty(&self) -> bool {
        self.pending.is_empty()
    }

    pub fn active_status(&self) -> crate::ClaudeRuntimeStatus {
        if self.is_empty() {
            crate::ClaudeRuntimeStatus::Running
        } else {
            crate::ClaudeRuntimeStatus::ApprovalRequired
        }
    }

    pub fn cancel(&mut self, id: &str) -> bool {
        let count = self.pending.len();
        self.pending.retain(|row| row.native_id != id);
        count != self.pending.len()
    }

    pub fn clear(&mut self) {
        self.pending.clear();
    }

    pub fn claim(&mut self, response: ClaudeApprovalResponse) -> Option<Value> {
        let index = self
            .pending
            .iter()
            .position(|row| row.approval.id == response.request_id)?;
        let pending = &self.pending[index];
        let approval = &pending.approval;
        let body = match response.decision {
            Decision::Decline if response.answers.is_none() => {
                json!({"behavior":"deny","message":"用户拒绝了本次操作"})
            }
            Decision::Accept if approval.input.is_object() => {
                let mut input = approval.input.clone();
                if approval.needs_input {
                    input["answers"] = map_answers(&input, response.answers?)?;
                } else if response.answers.is_some() {
                    return None;
                }
                json!({"behavior":"allow","updatedInput":input})
            }
            _ => return None,
        };
        let frame = json!({"type":"control_response","response":{
            "subtype":"success", "request_id":pending.native_id,"response":body
        }});
        self.pending.remove(index);
        Some(frame)
    }
}

fn valid_name(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 256
        && value.trim() == value
        && !value.chars().any(char::is_control)
}

fn map_answers(input: &Value, mut answers: BTreeMap<String, Answer>) -> Option<Value> {
    let questions = input["questions"].as_array()?;
    if questions.is_empty() || questions.len() > 32 || questions.len() != answers.len() {
        return None;
    }
    let mut mapped = Map::new();
    let mut bytes = 0;
    for question in questions {
        let text = question["question"]
            .as_str()
            .filter(|s| !s.trim().is_empty())?;
        let key = match question.get("id") {
            None | Some(Value::Null) => text,
            Some(Value::String(id)) if !id.trim().is_empty() => id,
            _ => return None,
        };
        let values = answers.remove(key)?.answers;
        if values.is_empty()
            || values.len() > 32
            || (values.len() > 1 && question["multiSelect"] != true)
        {
            return None;
        }
        for value in &values {
            bytes += value.len();
            if bytes > MAX_INPUT_BYTES || value.trim().is_empty() || value.contains('\0') {
                return None;
            }
        }
        if mapped
            .insert(text.to_owned(), Value::String(values.join(", ")))
            .is_some()
        {
            return None;
        }
    }
    Some(Value::Object(mapped))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(id: &str, tool: &str, input: Value) -> Value {
        json!({"request_id":id,"request":{"subtype":"can_use_tool","tool_name":tool,"input":input,
            "permission_suggestions":[{"scope":"do-not-return"}]}})
    }

    fn reply(id: Uuid, decision: &str, answers: Value) -> ClaudeApprovalResponse {
        serde_json::from_value(json!({"requestId":id,"decision":decision,"answers":answers}))
            .unwrap()
    }

    #[test]
    fn approval_echoes_only_original_input_and_never_reuses_native_ids() {
        let mut pending = Approvals::default();
        let input = json!({"file_path":"file.txt","offset":5});
        let request = event("native-one", "Read", input.clone());
        assert!(pending.insert(&request));
        assert!(pending.insert(&event("native-two", "Read", input.clone())));
        let rows = pending.snapshot();
        let id = rows[0].id;
        let projected = serde_json::to_string(&rows).unwrap();
        assert!(!projected.contains("native-one") && !projected.contains("do-not-return"));
        assert!(
            serde_json::from_value::<ClaudeApprovalResponse>(
                json!({"requestId":id,"decision":"accept","updatedInput":{}})
            )
            .is_err()
        );
        assert!(pending.claim(reply(id, "accept", json!({}))).is_none());
        assert_eq!(
            pending.claim(reply(id, "accept", Value::Null)),
            Some(json!({"type":"control_response",
            "response":{"subtype":"success","request_id":"native-one","response":{"behavior":"allow","updatedInput":input}}}))
        );
        assert!(pending.claim(reply(id, "accept", Value::Null)).is_none());
        assert!(!pending.insert(&request));
        assert!(pending.cancel("native-two"));
        assert!(
            pending
                .claim(reply(rows[1].id, "decline", Value::Null))
                .is_none()
        );
    }

    #[test]
    fn questions_require_exact_answers_and_broken_input_can_still_be_declined() {
        let mut pending = Approvals::default();
        assert!(pending.insert(&event(
            "q",
            "AskUserQuestion",
            json!({"questions":[
                {"id":"choice","question":"Choose","multiSelect":true}, {"question":"Explain"}
            ]})
        )));
        let id = pending.snapshot()[0].id;
        for answers in [
            json!({}),
            json!({"choice":{"answers":["x"]},"other":{"answers":["yes"]}}),
            json!({"choice":{"answers":[" "]},"Explain":{"answers":["x"]}}),
            json!({"choice":{"answers":["x"]},"Explain":{"answers":["x","y"]}}),
        ] {
            assert!(pending.claim(reply(id, "accept", answers)).is_none());
        }
        let frame = pending
            .claim(reply(
                id,
                "accept",
                json!({"choice":{"answers":["A","B"]},"Explain":{"answers":["text"]}}),
            ))
            .unwrap();
        assert_eq!(
            frame["response"]["response"]["updatedInput"]["answers"],
            json!({"Choose":"A, B","Explain":"text"})
        );
        for (index, input) in [
            Value::Null,
            json!({"questions":[]}),
            json!({"questions":[{}]}),
        ]
        .into_iter()
        .enumerate()
        {
            assert!(pending.insert(&event(&index.to_string(), "AskUserQuestion", input)));
            let id = pending.snapshot()[0].id;
            assert!(pending.claim(reply(id, "accept", json!({}))).is_none());
            let frame = pending.claim(reply(id, "decline", Value::Null)).unwrap();
            assert_eq!(frame["response"]["response"]["behavior"], "deny");
            assert!(frame["response"]["response"].get("updatedInput").is_none());
        }
    }
}
