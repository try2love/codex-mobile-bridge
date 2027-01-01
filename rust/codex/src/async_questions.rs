use anyhow::{Context, Result, ensure};
use bridge_domain::Operation;
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashSet};
use uuid::Uuid;

const MAX_QUESTIONS: usize = 32;
const MAX_OPTIONS: usize = 128;
const MAX_QUESTION_CHARS: usize = 4_096;
const MAX_OPTION_CHARS: usize = 1_024;
const MAX_REPLY_CHARS: usize = 100_000;
const REPLY_PREFIX: &str = "<send_user_message_question_reply>\n";
const REPLY_SUFFIX: &str = "\n</send_user_message_question_reply>";

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Reply<'a> {
    question_item_id: &'a str,
    question: &'a str,
    answer: &'a str,
}

pub fn requests(thread: &Value) -> Vec<Value> {
    let Some(turns) = thread.get("turns").and_then(Value::as_array) else {
        return Vec::new();
    };
    let answered = answered_question_ids(turns);
    let mut item_ids = HashSet::new();
    let mut result = Vec::new();
    for turn in turns {
        if !matches!(
            turn.get("status").and_then(Value::as_str),
            Some("inProgress" | "completed")
        ) {
            continue;
        }
        let Some(turn_id) = turn
            .get("id")
            .and_then(Value::as_str)
            .filter(|value| valid_id(value))
        else {
            continue;
        };
        let Some(items) = turn.get("items").and_then(Value::as_array) else {
            continue;
        };
        for item in items {
            if item.get("type").and_then(Value::as_str) != Some("agentMessage") {
                continue;
            }
            let Some(item_id) = item
                .get("id")
                .and_then(Value::as_str)
                .filter(|value| valid_id(value))
            else {
                continue;
            };
            if !item_ids.insert(item_id.to_owned()) {
                continue;
            }
            let Some(questions) = item.get("questions").and_then(Value::as_array) else {
                continue;
            };
            if questions.is_empty() || questions.len() > MAX_QUESTIONS {
                continue;
            }
            let mut projected = Vec::new();
            for (index, question) in questions.iter().enumerate() {
                let Some(title) = question
                    .get("title")
                    .and_then(Value::as_str)
                    .filter(|value| {
                        !value.trim().is_empty() && value.chars().count() <= MAX_QUESTION_CHARS
                    })
                else {
                    continue;
                };
                let Some(options) = project_options(question.get("options")) else {
                    continue;
                };
                let Ok(id) =
                    serde_json::to_string(&json!(["request_user_input_async", item_id, index]))
                else {
                    continue;
                };
                if answered.contains(&id) {
                    continue;
                }
                projected.push(json!({"id":id,"question":title,"options":options}));
            }
            if !projected.is_empty() {
                result.push(json!({
                    "id":format!("async:{turn_id}:{item_id}"),
                    "method":"bridge/requestUserInputAsync",
                    "supported":true,
                    "params":{"questions":projected}
                }));
            }
        }
    }
    result
}

/// Apply local dismissals only to asynchronous question cards.
pub fn visible_async_question_request(
    mut request: Value,
    skipped: &HashSet<String>,
) -> Option<Value> {
    if request["method"] != "bridge/requestUserInputAsync" {
        return None;
    }
    let questions = request
        .get_mut("params")?
        .get_mut("questions")?
        .as_array_mut()?;
    questions.retain(|question| {
        question["id"]
            .as_str()
            .is_some_and(|id| !skipped.contains(id))
    });
    if questions.is_empty() {
        return None;
    }
    Some(request)
}

/// Derive the receipt and operation from the host's visible questions, in native order.
pub fn prepare_async_question_answer(
    thread: Uuid,
    request: &Value,
    answers: BTreeMap<String, Vec<String>>,
) -> Result<(Uuid, Operation)> {
    let request_id = request["id"].as_str().context("异步问题请求标识无效")?;
    let question_ids = request["params"]["questions"]
        .as_array()
        .context("异步问题内容已变化")?
        .iter()
        .map(|question| {
            question["id"]
                .as_str()
                .map(str::to_owned)
                .context("异步问题标识无效")
        })
        .collect::<Result<Vec<_>>>()?;
    let mut normalized = BTreeMap::new();
    for (id, mut values) in answers {
        ensure!(values.len() == 1, "每个异步问题必须提供一个答案");
        normalized.insert(id, values.remove(0));
    }
    let reply = reply_text(request, &question_ids, &normalized).context("请回答所有当前问题")?;
    let submission = submission_id(thread, request_id, &reply);
    Ok((
        submission,
        Operation::AnswerAsyncQuestion {
            request_id: request_id.to_owned(),
            question_ids,
            answers: normalized,
        },
    ))
}

pub fn reply_text(
    request: &Value,
    question_ids: &[String],
    answers: &BTreeMap<String, String>,
) -> Result<String> {
    ensure!(
        request.get("method").and_then(Value::as_str) == Some("bridge/requestUserInputAsync"),
        "异步问题请求已变化"
    );
    ensure!(
        !question_ids.is_empty() && question_ids.len() <= MAX_QUESTIONS,
        "异步问题集合无效"
    );
    let requested = question_ids.iter().collect::<HashSet<_>>();
    ensure!(requested.len() == question_ids.len(), "异步问题标识重复");
    ensure!(
        answers.len() == question_ids.len()
            && question_ids.iter().all(|id| answers.contains_key(id)),
        "请回答所有当前问题"
    );
    ensure!(
        answers
            .values()
            .all(|answer| { !answer.trim().is_empty() && answer.chars().count() <= 20_000 }),
        "每个异步问题答案必须为 1 至 20,000 个字符"
    );
    let questions = request
        .get("params")
        .and_then(|params| params.get("questions"))
        .and_then(Value::as_array)
        .context("异步问题集合已变化")?;
    let mut replies = Vec::with_capacity(question_ids.len());
    let mut found = HashSet::new();
    for question in questions {
        let Some(question_id) = question.get("id").and_then(Value::as_str) else {
            continue;
        };
        if !requested.contains(&question_id.to_owned()) {
            continue;
        }
        let title = question
            .get("question")
            .and_then(Value::as_str)
            .context("异步问题内容已变化")?;
        let answer = answers.get(question_id).context("异步问题答案缺失")?;
        replies.push(Reply {
            question_item_id: question_id,
            question: title,
            answer,
        });
        found.insert(question_id.to_owned());
    }
    ensure!(
        found.len() == question_ids.len(),
        "异步问题已过期或不属于当前请求"
    );
    let text = format!(
        "{REPLY_PREFIX}{}{REPLY_SUFFIX}",
        serde_json::to_string(&replies)?
    );
    ensure!(
        text.chars().count() <= MAX_REPLY_CHARS,
        "异步问题答案总长度过大"
    );
    Ok(text)
}

pub fn submission_id(thread_id: Uuid, request_id: &str, reply: &str) -> Uuid {
    Uuid::new_v5(&thread_id, format!("{request_id}{reply}").as_bytes())
}

fn project_options(value: Option<&Value>) -> Option<Vec<Value>> {
    let Some(value) = value else {
        return Some(Vec::new());
    };
    if value.is_null() {
        return Some(Vec::new());
    }
    let options = value.as_array()?;
    if options.len() > MAX_OPTIONS {
        return None;
    }
    let mut projected = Vec::with_capacity(options.len());
    for option in options {
        let label = option.as_str()?;
        if label.chars().count() > MAX_OPTION_CHARS {
            return None;
        }
        projected.push(json!({"label":label}));
    }
    Some(projected)
}

fn valid_id(value: &str) -> bool {
    !value.trim().is_empty() && value.len() <= 256 && !value.chars().any(char::is_control)
}

fn answered_question_ids(turns: &[Value]) -> HashSet<String> {
    turns
        .iter()
        .filter_map(|turn| turn["items"].as_array())
        .flatten()
        .filter_map(message_text)
        .flat_map(|text| reply_question_ids(&text))
        .collect()
}

pub(crate) fn has_reply(item: &Value) -> bool {
    message_text(item).is_some_and(|text| !reply_question_ids(&text).is_empty())
}

fn message_text(item: &Value) -> Option<String> {
    if item["type"] != "userMessage" {
        return None;
    }
    let mut text = String::new();
    for part in item["content"].as_array()? {
        if part["type"] == "text" {
            text.push_str(part["text"].as_str()?);
        }
    }
    Some(text)
}

fn reply_question_ids(text: &str) -> Vec<String> {
    let text = text.trim();
    let Some(json) = text
        .strip_prefix("<send_user_message_question_reply>")
        .and_then(|text| text.strip_suffix("</send_user_message_question_reply>"))
        .map(str::trim)
    else {
        return Vec::new();
    };
    let Ok(value) = serde_json::from_str::<Value>(json) else {
        return Vec::new();
    };
    let Some(replies) = value.as_array() else {
        return Vec::new();
    };
    replies
        .iter()
        .filter_map(|reply| {
            reply
                .get("questionItemId")
                .and_then(Value::as_str)
                .map(str::to_owned)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn question_thread() -> Value {
        json!({"turns":[
            {"id":"turn-question","status":"completed","items":[
                {"type":"agentMessage","id":"call-question","questions":[
                    {"title":"Which layout?","options":["Compact","Spacious"]},
                    {"title":"Any notes?"}
                ]}
            ]},
            {"id":"turn-current","status":"inProgress","items":[]}
        ]})
    }

    fn question_reply_text() -> String {
        let question_id = "[\"request_user_input_async\",\"call-question\",0]";
        let reply = json!([{
            "questionItemId":question_id,
            "question":"Which layout?",
            "answer":"Compact"
        }]);
        format!("{REPLY_PREFIX}{}{REPLY_SUFFIX}", reply)
    }

    #[test]
    fn projects_async_questions_with_compatible_stable_ids() {
        let requests = requests(&question_thread());

        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0]["id"], "async:turn-question:call-question");
        assert_eq!(requests[0]["method"], "bridge/requestUserInputAsync");
        assert_eq!(
            requests[0]["params"]["questions"][0]["id"],
            "[\"request_user_input_async\",\"call-question\",0]"
        );
        assert_eq!(
            requests[0]["params"]["questions"][0]["options"],
            json!([{"label":"Compact"},{"label":"Spacious"}])
        );
        assert_eq!(requests[0]["params"]["questions"][1]["options"], json!([]));
    }

    #[test]
    fn only_current_user_message_content_answers_questions() {
        let mut thread = question_thread();
        let reply = question_reply_text();
        thread["turns"][1]["items"] = json!([
            {"type":"steeringUserMessage","status":"rejected","input":[{"type":"text","text":reply}]},
            {"type":"functionCallOutput","output":reply},
            {"type":"agentMessage","text":reply},
            {"type":"userMessage","content":[{"type":"text","text":reply}]}
        ]);
        let remaining = requests(&thread);
        assert_eq!(
            remaining[0]["params"]["questions"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        assert_eq!(
            remaining[0]["params"]["questions"][0]["id"],
            "[\"request_user_input_async\",\"call-question\",1]"
        );

        thread["turns"][1]["items"] = json!([
            {"type":"steeringUserMessage","status":"accepted","input":[{"type":"text","text":reply}]},
            {"type":"userMessage","input":[{"type":"text","text":reply}]},
            {"type":"userMessage","content":reply},
            {"type":"userMessage","content":[{"type":"image","text":reply}]}
        ]);
        assert_eq!(
            requests(&thread)[0]["params"]["questions"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
    }

    #[test]
    fn request_status_and_malformed_question_data_fail_closed() {
        let mut thread = question_thread();
        thread["turns"][0]["status"] = json!("interrupted");
        assert!(requests(&thread).is_empty());

        let mut thread = question_thread();
        thread["turns"][0]["items"][0]["questions"][0]["options"] = json!([{"secret":"value"}]);
        let projected = requests(&thread);
        assert_eq!(projected.len(), 1);
        assert_eq!(
            projected[0]["params"]["questions"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        assert_eq!(
            projected[0]["params"]["questions"][0]["id"],
            "[\"request_user_input_async\",\"call-question\",1]"
        );
    }

    #[test]
    fn creates_compact_reply_marker_and_deterministic_submission_id() -> Result<()> {
        let request = requests(&question_thread()).remove(0);
        let questions = request["params"]["questions"].as_array().unwrap();
        let question_ids = questions
            .iter()
            .map(|question| question["id"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>();
        let answers = BTreeMap::from([
            (question_ids[0].clone(), "紧凑".to_owned()),
            (question_ids[1].clone(), "没有".to_owned()),
        ]);
        let reply = reply_text(&request, &question_ids, &answers)?;

        assert_eq!(
            reply,
            "<send_user_message_question_reply>\n[{\"questionItemId\":\"[\\\"request_user_input_async\\\",\\\"call-question\\\",0]\",\"question\":\"Which layout?\",\"answer\":\"紧凑\"},{\"questionItemId\":\"[\\\"request_user_input_async\\\",\\\"call-question\\\",1]\",\"question\":\"Any notes?\",\"answer\":\"没有\"}]\n</send_user_message_question_reply>"
        );
        let thread = Uuid::new_v4();
        assert_eq!(
            submission_id(thread, request["id"].as_str().unwrap(), &reply),
            submission_id(thread, request["id"].as_str().unwrap(), &reply)
        );
        assert_ne!(
            submission_id(thread, request["id"].as_str().unwrap(), &reply),
            submission_id(
                thread,
                request["id"].as_str().unwrap(),
                &(reply.clone() + " ")
            )
        );
        Ok(())
    }

    #[test]
    fn rejects_missing_extra_empty_and_oversized_answers() {
        let request = requests(&question_thread()).remove(0);
        let question_id = request["params"]["questions"][0]["id"]
            .as_str()
            .unwrap()
            .to_owned();
        assert!(
            reply_text(
                &request,
                std::slice::from_ref(&question_id),
                &BTreeMap::new()
            )
            .is_err()
        );
        assert!(
            reply_text(
                &request,
                std::slice::from_ref(&question_id),
                &BTreeMap::from([(question_id.clone(), " ".to_owned())])
            )
            .is_err()
        );
        assert!(
            reply_text(
                &request,
                std::slice::from_ref(&question_id),
                &BTreeMap::from([(question_id.clone(), "x".repeat(20_001))])
            )
            .is_err()
        );
        assert!(reply_text(&request, &[], &BTreeMap::new()).is_err());
    }
}
