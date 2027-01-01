//! Read only tasks owned by this conversation and its native surface. A name
//! on a board is display metadata, never authority to open a child transcript.
use super::{Session, Store, checked_bytes, database, present, transcript};
use crate::workspace::bounded_file_tail;
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
};
use uuid::Uuid;

const MAX_TASKS: usize = 128;
const MAX_DETAIL: usize = 64 * 1024;
const BOARD: &str = "swarm:board";
const BOARD_FILES: [&str; 4] = ["swarm.json", "plan.json", "members.json", "board.jsonl"];

fn system_dir(root: &Path, cid: &str) -> Result<Option<PathBuf>> {
    let mut path = root.to_path_buf();
    for component in ["brain", cid, ".system_generated"] {
        path.push(component);
        if !present(&path, true)? {
            return Ok(None);
        }
    }
    Ok(Some(path))
}

fn relative(root: &Path, file: &Path) -> Result<String> {
    let path = file.strip_prefix(root)?.to_str().context("任务路径无效")?;
    Ok(path.replace(std::path::MAIN_SEPARATOR, "/"))
}

struct Child {
    id: String,
    title: String,
    steps: i64,
    status: &'static str,
}

fn children(session: &Session) -> Result<Vec<Child>> {
    let db = database(&session.root)?;
    // Older local indexes have no task state columns. Only select fields
    // declared in this schema, and never infer a live writer from the index.
    let columns = db
        .prepare("SELECT name FROM pragma_table_info('conversation_summaries')")?
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<HashSet<_>>>()?;
    let optional = |name: &'static str, default: &'static str| {
        if columns.contains(name) {
            name
        } else {
            default
        }
    };
    let sql = format!("WITH direct AS (
            SELECT conversation_id FROM conversation_summaries WHERE parent_conversation_id=?1
            ORDER BY last_modified_time DESC LIMIT 128
        ) SELECT conversation_id,substr(coalesce(title,''),1,512),coalesce(step_count,0),
            coalesce({},''),coalesce({},0) FROM conversation_summaries
        WHERE conversation_id<>?1 AND (parent_conversation_id=?1 OR parent_conversation_id IN direct)
        ORDER BY (parent_conversation_id=?1) DESC,last_modified_time DESC,conversation_id LIMIT 128",
        optional("status","''"),optional("killed","0"));
    let mut query = db.prepare(&sql)?;
    let mut rows = query.query([&session.cid])?;
    let mut result = Vec::new();
    while let Some(row) = rows.next()? {
        let id: String = row.get(0)?;
        if id.len() != 36 || Uuid::parse_str(&id).is_err() {
            continue;
        }
        let state: String = row.get(3)?;
        let status = if row.get::<_, bool>(4)? {
            "killed"
        } else if state.contains("ERROR") || state.contains("FAIL") {
            "failed"
        } else {
            "completed"
        };
        result.push(Child {
            id,
            title: row.get(1)?,
            steps: row.get(2)?,
            status,
        });
    }
    Ok(result)
}

fn files(dir: &Path) -> Result<Vec<(String, PathBuf)>> {
    let tasks = dir.join("tasks");
    if !present(&tasks, true)? {
        return Ok(vec![]);
    }
    let mut files = Vec::new();
    for entry in fs::read_dir(tasks)?.take(1024) {
        let entry = entry?;
        let name = entry.file_name();
        let Some(index) = name
            .to_str()
            .and_then(|s| s.strip_prefix("task-"))
            .and_then(|s| s.strip_suffix(".log"))
            .and_then(|s| s.parse::<u64>().ok())
        else {
            continue;
        };
        if name.to_str() == Some(&format!("task-{index}.log")) && present(&entry.path(), false)? {
            files.push((index, entry.path()));
        }
    }
    files.sort_unstable_by_key(|(index, _)| std::cmp::Reverse(*index));
    Ok(files
        .into_iter()
        .take(MAX_TASKS)
        .map(|(i, p)| (format!("bg:{i}"), p))
        .collect())
}

pub(super) fn watch(
    session: &Session,
    stamp: &mut impl FnMut(PathBuf) -> Result<()>,
) -> Result<()> {
    if let Some(dir) = system_dir(&session.root, &session.cid)? {
        let swarm = dir.join("swarm");
        if present(&swarm, true)? {
            for name in BOARD_FILES {
                stamp(swarm.join(name))?;
            }
        }
        for (_, path) in files(&dir)? {
            stamp(path)?;
        }
    }
    for child in children(session)? {
        if let Some(dir) = system_dir(&session.root, &child.id)?
            && present(&dir.join("logs"), true)?
        {
            stamp(dir.join("logs/transcript.jsonl"))?;
            stamp(dir.join("logs/transcript_full.jsonl"))?;
        }
    }
    Ok(())
}

fn label(value: &Value) -> &str {
    let text = value.as_str().unwrap_or_default().trim();
    &text[..text.floor_char_boundary(512)]
}

#[derive(Default)]
struct Board {
    title: String,
    overview: String,
    entries: Vec<Value>,
    truncated: bool,
    members: Vec<Member>,
}

struct Member {
    id: String,
    name: String,
    description: String,
}

impl Board {
    fn load(root: &Path, dir: &Path) -> Result<Option<Self>> {
        let dir = dir.join("swarm");
        if !present(&dir, true)? {
            return Ok(None);
        }
        let mut found = false;
        let mut document = |name: &str| -> Result<Value> {
            let path = dir.join(name);
            if !present(&path, false)? {
                return Ok(Value::Null);
            }
            found = true;
            let bytes = checked_bytes(root, &relative(root, &path)?, 256 * 1024)?;
            Ok(serde_json::from_slice(&bytes)?)
        };
        let plan = document("plan.json")?;
        let members = document("members.json")?;
        let meta = document("swarm.json")?;
        let path = dir.join("board.jsonl");
        let has_entries = present(&path, false)?;
        if !has_entries && !found {
            return Ok(None);
        }
        let title = [&plan["goal"]["title"], &members["title"], &meta["title"]]
            .into_iter()
            .map(label)
            .find(|s| !s.is_empty())
            .unwrap_or("Swarm Board");
        let mut board = Self {
            title: title.to_owned(),
            overview: format!("### {title}\n{}", label(&plan["goal"]["line"])),
            ..Default::default()
        };
        if let Some(threads) = plan["threads"].as_array() {
            for thread in threads.iter().take(64) {
                board.overview.push_str(&format!(
                    "\n- **{}** {}",
                    label(&thread["title"]),
                    label(&thread["goal"])
                ));
            }
        }
        if let Some(rows) = members["members"].as_object() {
            for (name, member) in rows.iter().take(MAX_TASKS) {
                if name.len() > 512 || !member.is_object() {
                    continue;
                }
                let model = member.get("applied_model").unwrap_or(&member["model"]);
                let description = [
                    label(&member["role"]),
                    label(model),
                    label(&plan["tasks"][name]),
                ]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" · ");
                board
                    .overview
                    .push_str(&format!("\n- **@{name}** {description}"));
                board.members.push(Member {
                    id: label(&member["conversation_id"]).to_owned(),
                    name: name.to_owned(),
                    description,
                });
            }
        }
        if has_entries {
            let (data, truncated) = bounded_file_tail(root, &relative(root, &path)?, MAX_DETAIL)
                .map_err(anyhow::Error::msg)?;
            board.truncated = truncated;
            for line in data.split(|b| *b == b'\n').skip(usize::from(truncated)) {
                let Ok(item) = serde_json::from_slice::<Value>(line) else {
                    continue;
                };
                let Some(text) = item["text"].as_str() else {
                    continue;
                };
                let seq = item["seq"]
                    .as_u64()
                    .unwrap_or(board.entries.len() as u64 + 1);
                board
                    .entries
                    .push(json!({"seq":seq,"text":text,"agent":label(&item["agent"]),
                    "kind":label(&item["kind"]),"time":label(&item["time"])}));
            }
        }
        Ok(Some(board))
    }
}

impl Store {
    pub fn tasks(&self, id: &str, selected: Option<&str>) -> Result<Value> {
        let session = self.target(id)?;
        let mut tasks = vec![];
        let mut board = None;
        if let Some(dir) = system_dir(&session.root, &session.cid)? {
            for (key, path) in files(&dir)? {
                let task = json!({"id":key,"title":format!("后台任务 #{}",&key[3..]),"kind":"background",
                    "status":"completed","cancellable":false,"expandable":true});
                if selected == Some(&key) {
                    let (bytes, truncated) = bounded_file_tail(
                        &session.root,
                        &relative(&session.root, &path)?,
                        MAX_DETAIL,
                    )
                    .map_err(anyhow::Error::msg)?;
                    return Ok(
                        json!({"task":task,"detail":{"kind":"background","truncated":truncated,"text":String::from_utf8_lossy(&bytes)}}),
                    );
                }
                tasks.push(task);
            }
            board = Board::load(&session.root, &dir)?;
        }
        if let Some(board) = &board {
            let task = json!({"id":BOARD,"kind":"swarm","title":board.title,"status":"completed","cancellable":false,"expandable":true,
                "subtitle":format!("{} 名成员 · {} 条留言",board.members.len(),board.entries.len())});
            if selected == Some(BOARD) {
                return Ok(
                    json!({"task":task,"detail":{"kind":"swarm","text":board.overview,"entries":board.entries,"truncated":board.truncated}}),
                );
            }
            tasks.push(task);
        }
        for child in children(&session)? {
            if selected.is_some_and(|s| s != child.id) {
                continue;
            }
            let member = board
                .as_ref()
                .and_then(|b| b.members.iter().find(|member| member.id == child.id));
            let title = if !child.title.trim().is_empty() {
                &child.title
            } else {
                member.map_or("子代理", |m| m.name.as_str())
            };
            let description = member.map_or("", |m| m.description.as_str());
            let mut logged = false;
            if let Some(dir) = system_dir(&session.root, &child.id)?
                && present(&dir.join("logs"), true)?
            {
                logged = present(&dir.join("logs/transcript.jsonl"), false)?;
            }
            let task = json!({"id":child.id,"title":title,"subtitle":format!("{} 步 {description}",child.steps),
                "kind":"subagent","status":child.status,"cancellable":false,"expandable":logged || member.is_some()});
            if selected.is_some() {
                let (mut entries, truncated) = if logged {
                    let nested = Session {
                        root: session.root.clone(),
                        cid: child.id.clone(),
                        summary: Value::Null,
                    };
                    transcript::task_entries(&nested)?
                } else {
                    (vec![], false)
                };
                if let (Some(member), Some(board)) = (member, &board) {
                    entries.extend(
                        board
                            .entries
                            .iter()
                            .filter(|e| e["agent"] == member.name)
                            .cloned(),
                    );
                }
                ensure!(
                    children(&session)?.iter().any(|c| c.id == child.id),
                    "子任务归属已变化"
                );
                return Ok(
                    json!({"task":task,"detail":{"kind":"subagent","text":description,"entries":entries,"truncated":truncated}}),
                );
            }
            tasks.push(task);
        }
        ensure!(selected.is_none(), "任务不属于当前会话");
        Ok(json!({"tasks":tasks}))
    }
}
