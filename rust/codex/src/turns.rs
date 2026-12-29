//! Native app-server pages. A metadata read alone never proves an empty history.
use crate::live::AppServerRequests;
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    time::Duration,
};
use uuid::Uuid;

const PAGE_SIZE: usize = 100;
const MAX_PAGES: usize = 64;
const MAX_QUESTION_BYTES: usize = 4 * 1024 * 1024;

pub(crate) fn latest_params(thread: Uuid) -> Value {
    json!({"threadId":thread,"sortDirection":"desc","limit":1,"itemsView":"notLoaded"})
}

fn identifier(value: &Value) -> Result<&str> {
    value
        .as_str()
        .filter(|id| !id.trim().is_empty() && id.len() <= 256 && !id.chars().any(char::is_control))
        .context("原生回合或条目标识无效")
}

fn check_header(turn: &Value) -> Result<()> {
    identifier(&turn["id"])?;
    ensure!(
        turn["itemsView"] == "notLoaded" && turn["items"].as_array().is_some_and(Vec::is_empty),
        "原生回合摘要格式无效"
    );
    ensure!(
        matches!(
            turn["status"].as_str(),
            Some("completed" | "failed" | "interrupted" | "inProgress")
        ),
        "原生回合状态无效"
    );
    Ok(())
}

pub(crate) async fn latest(
    client: &impl AppServerRequests,
    thread: Uuid,
    timeout: Duration,
) -> Result<Value> {
    let mut page = client
        .request("thread/turns/list", latest_params(thread), timeout)
        .await?;
    let turns = page["data"].as_array().context("缺少原生回合页")?;
    match turns.as_slice() {
        [] => ensure!(page["nextCursor"].is_null(), "原生回合页不完整"),
        [turn] => check_header(turn)?,
        _ => anyhow::bail!("原生回合数超出请求范围"),
    }
    Ok(page["data"].take())
}

// Questions can outlive their originating turn. Read native headers and messages
// from the same revision, discarding tool output and unrelated message bodies.
pub(crate) async fn question_turns(client: &impl AppServerRequests, thread: Uuid) -> Result<Value> {
    let timeout = Duration::from_secs(5);
    let mut turns = Vec::new();
    let mut by_turn = HashMap::new();
    let mut revision = None;
    let mut cursor = Cursor::default();
    loop {
        let page = client
            .request(
                "thread/turns/list",
                json!({
                    "threadId":thread,"sortDirection":"desc","itemsView":"notLoaded",
                    "limit":PAGE_SIZE,"cursor":cursor.next
                }),
                timeout,
            )
            .await?;
        let rows = cursor.advance(&page)?;
        if rows.is_empty() && turns.is_empty() {
            return Ok(json!([]));
        }
        let current = page["itemsRevision"]
            .as_str()
            .filter(|s| !s.is_empty())
            .context("缺少原生历史修订")?;
        ensure!(
            revision.get_or_insert_with(|| current.to_owned()) == current,
            "原生历史已变化"
        );
        for row in rows {
            check_header(row)?;
            let id = identifier(&row["id"])?;
            ensure!(
                by_turn.insert(id.to_owned(), turns.len()).is_none(),
                "原生回合标识重复"
            );
            ensure!(
                turns.is_empty() || row["status"] != "inProgress",
                "原生历史存在冲突的活动回合"
            );
            turns.push(json!({"id":id,"status":row["status"],"items":[]}));
        }
        if cursor.next.is_none() {
            break;
        }
    }
    let mut cursor = Cursor::default();
    let mut retained = 0;
    let mut questions = HashSet::new();
    loop {
        let page = client
            .request(
                "thread/items/list",
                json!({
                    "threadId":thread,"sortDirection":"asc","cursor":cursor.next,"limit":PAGE_SIZE,
                    "deferImages":true,"deferOutput":{"commandExecution":true,"mcpToolCall":true}
                }),
                timeout,
            )
            .await?;
        for entry in cursor.advance(&page)? {
            let index = by_turn
                .get(identifier(&entry["turnId"])?)
                .context("条目不属于已核验的回合")?;
            let item = &entry["item"];
            let id = identifier(&item["id"])?;
            let projected = match item["type"].as_str().context("原生条目缺少类型")? {
                "agentMessage" if !item["questions"].is_null() => {
                    ensure!(questions.insert(id.to_owned()), "异步问题标识重复");
                    json!({"type":"agentMessage","id":id,"questions":item["questions"]})
                }
                "userMessage" if crate::async_questions::has_reply(item) => {
                    json!({"type":"userMessage","content":item["content"]})
                }
                _ => continue,
            };
            retained += serde_json::to_vec(&projected)?.len();
            ensure!(retained <= MAX_QUESTION_BYTES, "异步问题记录超出读取上限");
            turns[*index]["items"]
                .as_array_mut()
                .expect("projected items")
                .push(projected);
        }
        if cursor.next.is_none() {
            break;
        }
    }
    let page = client
        .request("thread/turns/list", latest_params(thread), timeout)
        .await?;
    let last = &turns[0];
    ensure!(
        page["itemsRevision"].as_str() == revision.as_deref()
            && page["data"].as_array().is_some_and(|rows| rows.len() == 1)
            && page["data"][0]["id"] == last["id"]
            && page["data"][0]["status"] == last["status"],
        "原生历史已变化"
    );
    check_header(&page["data"][0])?;
    turns.reverse();
    Ok(Value::Array(turns))
}

#[derive(Default)]
struct Cursor {
    next: Option<String>,
    seen: HashSet<String>,
}

impl Cursor {
    fn advance<'a>(&mut self, page: &'a Value) -> Result<&'a [Value]> {
        let rows = page["data"].as_array().context("缺少原生历史页")?;
        ensure!(rows.len() <= PAGE_SIZE, "原生历史页超出请求范围");
        self.next = match &page["nextCursor"] {
            Value::Null => None,
            Value::String(next)
                if !rows.is_empty()
                    && !next.is_empty()
                    && next.len() <= 4096
                    && !next.chars().any(char::is_control)
                    && self.seen.len() + 1 < MAX_PAGES
                    && self.seen.insert(next.clone()) =>
            {
                Some(next.clone())
            }
            _ => anyhow::bail!("原生历史分页游标无效或超过读取上限"),
        };
        Ok(rows)
    }
}
