//! Claude Desktop revision 20. A Desktop row cannot be used as a Claude Code
//! resume target, even if its native id is a UUID.
mod control;
use super::{ClaudeCapabilities, HistoryEvent, timing, transcript, turns};
use anyhow::{Context, Result, ensure};
pub use control::{ArchiveProof, Change, Control};
use serde_json::{Value, json};
use std::collections::HashMap;
use uuid::Uuid;

pub const REVISION: u64 = 20;
pub const PREFIX: &str = "claude:desktop:";
const INVALID: &str = "Claude Desktop 会话信息无效，请刷新列表";
const CHANGED: &str = "Claude Desktop 会话已变化，请刷新列表";
const MAX_HISTORY: usize = 128 * 1024 * 1024;

pub enum Read {
    List,
    OfficialModels,
    Detail {
        id: String,
        before: Option<String>,
        limit: usize,
    },
}

pub trait Connector {
    fn account_kind(&self) -> Option<&str> {
        None
    }
    fn supports(&self, surface: &str, name: &str) -> bool;
    fn call(&mut self, surface: &str, method: &str, args: Value) -> Result<Value>;
}

#[derive(PartialEq, Eq, serde::Serialize)]
struct Session {
    surface: &'static str,
    native: String,
    cwd: String,
    native_cwd: Option<String>,
    folders: Vec<String>,
}

fn checked_id(value: &Value) -> Result<&str> {
    value
        .as_str()
        .filter(|s| !s.trim().is_empty() && s.len() <= 4096 && !s.chars().any(char::is_control))
        .context(INVALID)
}

impl Session {
    fn parse(surface: &'static str, row: &Value) -> Result<Self> {
        let native = checked_id(&row["sessionId"])?;
        let native_cwd = row["cwd"].as_str();
        let cwd = row["originCwd"]
            .as_str()
            .filter(|s| !s.is_empty())
            .or(native_cwd)
            .unwrap_or_default();
        let folders = match &row["userSelectedFolders"] {
            Value::Null => Vec::new(),
            Value::Array(paths) if paths.len() <= 256 => paths
                .iter()
                .map(|path| checked_id(path).map(str::to_owned))
                .collect::<Result<_>>()?,
            _ => anyhow::bail!(INVALID),
        };
        ensure!(
            cwd.len() <= 32768 && !cwd.chars().any(char::is_control),
            INVALID
        );
        Ok(Self {
            surface,
            native: native.into(),
            cwd: cwd.into(),
            native_cwd: native_cwd.map(str::to_owned),
            folders,
        })
    }

    fn project(&self, id: &str, row: &Value) -> Value {
        let active = row["turnRunning"] == true
            || row["isRunning"] == true
            || matches!(
                row["lifecycleState"].as_str(),
                Some("running" | "initializing")
            );
        let known = active || row["turnRunning"].is_boolean() || row["isRunning"].is_boolean();
        let updated = row["lastActivityAt"]
            .as_f64()
            .or_else(|| row["createdAt"].as_f64())
            .unwrap_or_default();
        json!({"id":id,"provider":"claude","backend": self.surface,"mode": self.surface,"host":"local",
            "title":row["title"].as_str().filter(|s| !s.trim().is_empty()).unwrap_or("未命名 Claude 会话"),
            "cwd":self.cwd, "model":row["model"].as_str(), "updatedAt":updated,
            "archived":row["isArchived"] == true || row["lifecycleState"] == "archived",
            "status":if active {"active"} else if known {"idle"} else {"unknown"}, "runtimeKnown":known,
            "readOnly":true, "capabilities":ClaudeCapabilities::default()})
    }
}

/// A fresh scope per signed connection also invalidates outstanding cursors.
pub struct Library {
    scope: Uuid,
    sessions: HashMap<String, Session>,
    pages: HashMap<(String, String), String>,
    anchors: HashMap<(String, Uuid), String>,
    owners: HashMap<String, control::Owner>,
}

impl Default for Library {
    fn default() -> Self {
        Self {
            scope: Uuid::new_v4(),
            sessions: HashMap::new(),
            pages: HashMap::new(),
            anchors: HashMap::new(),
            owners: HashMap::new(),
        }
    }
}

impl Library {
    pub fn read(&mut self, connector: &mut impl Connector, request: Read) -> Result<Value> {
        match request {
            Read::List => self.list(connector),
            Read::OfficialModels => {
                official_models(connector.call("code", "mobileAccount", json!([]))?)
            }
            Read::Detail { id, before, limit } => self.detail(connector, &id, before, limit),
        }
    }

    fn list(&mut self, connector: &mut impl Connector) -> Result<Value> {
        let batch = connector.call("code", "mobileList", json!([]))?;
        let mut sessions = HashMap::new();
        let mut rows = Vec::new();
        let mut coverage = json!({"code":false,"cowork":false});
        for surface in ["code", "cowork"] {
            if !connector.supports(surface, "getAll") {
                continue;
            }
            let values = batch[surface].as_array().context(INVALID)?;
            let mut native_ids = std::collections::HashSet::new();
            coverage[surface] = json!(true);
            for row in values {
                ensure!(native_ids.insert(checked_id(&row["sessionId"])?), INVALID);
                let session = Session::parse(surface, row)?;
                let key = serde_json::to_vec(&session)?;
                let id = format!("{PREFIX}{}", Uuid::new_v5(&self.scope, &key));
                rows.push(session.project(&id, row));
                ensure!(
                    sessions.len() < 50_000 && sessions.insert(id, session).is_none(),
                    INVALID
                );
            }
        }
        ensure!(coverage["code"] == true, INVALID);
        self.pages.retain(|(id, _), _| sessions.contains_key(id));
        self.anchors.retain(|(id, _), _| sessions.contains_key(id));
        self.owners.retain(|id, _| sessions.contains_key(id));
        self.sessions = sessions;
        Ok(
            json!({"connected":true,"readOnly":true,"sessions":rows,"complete":coverage["cowork"] == true,"coverage":coverage}),
        )
    }

    fn detail(
        &mut self,
        connector: &mut impl Connector,
        id: &str,
        before: Option<String>,
        mut limit: usize,
    ) -> Result<Value> {
        let session = self.sessions.get(id).context(CHANGED)?;
        ensure!((1..=100).contains(&limit), INVALID);
        let paging = if session.surface == "code" {
            "mobileHistory"
        } else {
            "mobileTranscriptWindow"
        };
        ensure!(
            connector.supports(session.surface, paging),
            "Claude Desktop 未提供当前历史分页协议"
        );
        let boundary = before
            .map(|token| {
                self.pages
                    .get(&(id.to_owned(), token))
                    .cloned()
                    .context(CHANGED)
            })
            .transpose()?;
        let mut detail = loop {
            let args = json!([session.native,{"historyLimit":limit,"historyBefore":boundary}]);
            let reply = connector.call(session.surface, "mobileDetail", args)?;
            if reply["historyPageTooLarge"] != true {
                break history_parts(connector, session, reply)?;
            }
            ensure!(limit > 1, "Claude 历史记录超出读取上限");
            limit /= 2;
        };
        ensure!(
            Session::parse(session.surface, &detail["session"])? == *session,
            CHANGED
        );
        let history = &detail["history"];
        let more = history["hasMore"].as_bool().context(INVALID)?;
        let next = if more {
            let cursor = checked_id(&history["before"])?;
            ensure!(Some(cursor) != boundary.as_deref(), INVALID);
            let token = Uuid::new_v5(&self.scope, format!("{id}:{cursor}").as_bytes()).to_string();
            if self.pages.len() >= 4096 {
                self.pages.clear();
            }
            self.pages.insert((id.into(), token.clone()), cursor.into());
            Some(token)
        } else {
            None
        };
        let rows = detail["transcript"].as_array_mut().context(INVALID)?;
        let mut events: Vec<HistoryEvent> = Vec::new();
        for data in rows.drain(..) {
            ensure!(data.is_object(), INVALID);
            if let Some(previous) = events.last_mut() {
                previous.clock = timing::clock(&previous.data, &data, &session.native);
            }
            events.push(HistoryEvent { data, clock: None });
        }
        let context = &detail["contextUsage"];
        let usage = match (
            context["usedTokens"].as_u64(),
            context["contextWindow"].as_u64(),
        ) {
            (Some(used), Some(window))
                if window > 0 && detail["contextUsageStatus"] == "available" =>
            {
                json!({"usedTokens":used,"contextWindow":window})
            }
            _ => Value::Null,
        };
        let mut result = json!({"connected":true,"readOnly":true,"session":session.project(id,&detail["session"]),
            "messages":transcript(&events), "turns":turns(&events), "contextUsage":usage,
            "history":{"hasMore":more,"before":next}, "capabilities":ClaudeCapabilities::default()});
        if session.surface == "code"
            && connector.account_kind().is_some()
            && connector.supports("code", "mobileFork")
            && detail["session"]["isArchived"] == false
        {
            control::project_anchors(self.scope, &mut self.anchors, id, &events, &mut result)?;
        }
        if boundary.is_none()
            && connector.account_kind().is_some()
            && connector.supports(session.surface, "getSession")
        {
            control::preview(self.scope, session, &detail["session"], &mut result)?;
            if session.can_archive(connector) {
                control::preview_archive(self.scope, session, &detail["session"], &mut result)?;
            }
            result["capabilities"]["create"] = json!(
                result["capabilities"]["resume"] == true
                    && connector.supports(session.surface, "start")
                    && (session.surface == "code" || !session.folders.is_empty())
            );
        }
        Ok(result)
    }
}

fn official_models(account: Value) -> Result<Value> {
    ensure!(
        account["provider"] == "claude"
            && account["readOnly"] == true
            && account["canManage"] == false
            && account["current"]["kind"] == "official",
        "Claude Desktop 未确认当前官方接入，请重新检查登录"
    );
    let mut groups = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for group in account["groups"].as_array().context(INVALID)? {
        let surface = group["surface"].as_str().context(INVALID)?;
        ensure!(
            matches!(surface, "code" | "cowork") && seen.insert(surface),
            INVALID
        );
        // A previous UI observation or the names in a transcript may belong
        // to another account. Only use the current selector snapshot.
        if group["source"] != "desktop-catalog" {
            continue;
        }
        let models = project_models(group)?;
        groups.push(json!({"surface":surface,"models":models,"source":"desktop-catalog"}));
    }
    Ok(json!({"provider":"claude","readOnly":true,"groups":groups}))
}

fn project_models(group: &Value) -> Result<Vec<Value>> {
    let rows = group["models"].as_array().context(INVALID)?;
    ensure!(rows.len() <= 10000, INVALID);
    let mut models = Vec::new();
    for row in rows {
        let id = row["id"]
            .as_str()
            .filter(|id| super::valid_model_text(id, 256) && !id.chars().any(char::is_whitespace))
            .context(INVALID)?;
        let name = row["name"]
            .as_str()
            .filter(|name| super::valid_model_text(name, 512))
            .unwrap_or(id);
        let efforts: Vec<_> = row["efforts"]
            .as_array()
            .context(INVALID)?
            .iter()
            .filter_map(Value::as_str)
            .filter(|s| super::valid_model_text(s, 32))
            .take(16)
            .collect();
        models.push(json!({"id":id,"name":name,"efforts":efforts}));
    }
    Ok(models)
}

fn history_parts(
    connector: &mut impl Connector,
    session: &Session,
    mut value: Value,
) -> Result<Value> {
    if value.get("historyPart").is_none() {
        return Ok(value);
    }
    let transfer = checked_id(&value["historyPart"]["transfer"])?.to_owned();
    ensure!(
        transfer.len() == 32 && transfer.bytes().all(|c| c.is_ascii_hexdigit()),
        INVALID
    );
    let mut text = String::new();
    for number in 0..64 {
        let part = &value["historyPart"];
        ensure!(
            part["transfer"] == transfer && part["number"] == number,
            INVALID
        );
        let chunk = part["text"].as_str().context(INVALID)?;
        ensure!(
            text.len() + chunk.len() <= MAX_HISTORY,
            "Claude 历史记录超出读取上限"
        );
        text.push_str(chunk);
        if part["done"].as_bool().context(INVALID)? {
            return serde_json::from_str(&text).context(INVALID);
        }
        value = connector.call(
            session.surface,
            "mobileHistoryPart",
            json!([session.native, transfer, number + 1]),
        )?;
    }
    anyhow::bail!(INVALID)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    #[test]
    fn official_models_require_a_current_selector_and_an_explicit_account_kind() -> Result<()> {
        let mut reply = json!({"provider":"claude","readOnly":true,"canManage":false,"current":null,
            "groups":[{"surface":"code","source":"session-history","models":[{"id":"old"}]},
                {"surface":"cowork","source":"desktop-catalog","models":[{"id":"allowed","efforts":["high"],"secret":"hidden"}]}]});
        ensure!(official_models(reply.clone()).is_err());
        reply["current"] = json!({"kind":"api"});
        ensure!(official_models(reply.clone()).is_err());
        reply["current"] = json!({"kind":"official"});
        let models = official_models(reply)?;
        assert_eq!(
            models["groups"],
            json!([{"surface":"cowork","source":"desktop-catalog","models":[{"id":"allowed","name":"allowed","efforts":["high"]}]}])
        );
        Ok(())
    }

    struct Replies(VecDeque<Value>);

    impl Connector for Replies {
        fn supports(&self, surface: &str, _: &str) -> bool {
            surface == "code"
        }
        fn call(&mut self, surface: &str, method: &str, args: Value) -> Result<Value> {
            assert_eq!(surface, "code");
            let step = self.0.pop_front().context("unexpected repeated request")?;
            assert_eq!(method, step["method"]);
            assert_eq!(args, step["args"]);
            Ok(step["reply"].clone())
        }
    }

    #[test]
    fn desktop_shrinks_pages_and_assembles_only_the_same_transfer() -> Result<()> {
        let session = json!({"sessionId":"native","cwd":"/work"});
        let transfer = "0123456789abcdef0123456789abcdef";
        let detail = json!({"session":session,"history":{"hasMore":false},"transcript":[
            {"type":"assistant","uuid":"a","message":{"content":"正文"}},
            {"type":"user","isSidechain":true,"message":{"content":"PRIVATE_SIDE"}}
        ]})
        .to_string();
        let (first, second) = detail.split_at(1);
        let mut replies = Replies(VecDeque::from([
            json!({"method":"mobileList","args":[],"reply":{"code":[session]}}),
            json!({"method":"mobileDetail","args":["native",{"historyBefore":null,"historyLimit":2}],"reply":{"historyPageTooLarge":true}}),
            json!({"method":"mobileDetail","args":["native",{"historyBefore":null,"historyLimit":1}],"reply":{"historyPart":{"transfer":transfer,"number":0,"text":first,"done":false}}}),
            json!({"method":"mobileHistoryPart","args":["native",transfer,1],"reply":{"historyPart":{"transfer":transfer,"number":1,"text":second,"done":true}}}),
        ]));
        let mut library = Library::default();
        let listing = library.read(&mut replies, Read::List)?;
        assert_eq!(listing["complete"], false);
        let id = listing["sessions"][0]["id"].as_str().unwrap();
        let result = library.read(
            &mut replies,
            Read::Detail {
                id: id.into(),
                before: None,
                limit: 2,
            },
        )?;
        assert_eq!(result["messages"][0]["text"], "正文");
        assert!(!result.to_string().contains("PRIVATE_SIDE"));
        assert!(replies.0.is_empty());
        let request =
            json!({"historyPart":{"transfer":transfer,"number":1,"text":detail,"done":true}});
        assert!(history_parts(&mut replies, &library.sessions[id], request).is_err());
        Ok(())
    }
}
