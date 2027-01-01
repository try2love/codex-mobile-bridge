//! The desktop uses the read interface. Only an explicitly attached session
//! can construct a native command for the gateway.
use super::identity::{CHANGED, Candidate, Endpoint, Pinned, Plugin};
use anyhow::{Context, Result, ensure};
use reqwest::{Client, StatusCode, redirect::Policy};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{collections::HashSet, time::Duration};
use zeroize::Zeroizing;

const OFFLINE: &str = "Harness 档案尚未连接，请在原客户端重新加载接入插件";
const INVALID: &str = "Harness 插件返回的接入资料无效";

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Identity {
    connected: bool,
    bridge_revision: u32,
    plugin: Plugin,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WatchReply {
    cursor: uuid::Uuid,
}

/// Bound once to a top-level session and the endpoint that resolved it.
/// The cursor never leaves this adapter and conveys no write authority.
pub struct SessionWatch {
    owner: Verified,
    session: String,
    cursor: uuid::Uuid,
}

impl SessionWatch {
    pub async fn changed(&mut self) -> Result<bool> {
        let reader = self.owner.connect().await?;
        let next = reader.watch(&self.session, Some(self.cursor)).await?;
        let changed = self.cursor != next;
        self.cursor = next;
        Ok(changed)
    }
}

#[derive(Deserialize)]
struct Source {
    id: String,
    label: String,
    kind: String,
}

#[derive(Deserialize)]
struct Group {
    id: String,
    name: String,
    models: Vec<Model>,
}

#[derive(Deserialize, serde::Serialize)]
struct Model {
    id: String,
    name: String,
    #[serde(default)]
    efforts: Vec<String>,
    #[serde(rename = "defaultEffort", skip_serializing_if = "Option::is_none")]
    default_effort: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Account {
    provider: String,
    read_only: bool,
    can_manage: bool,
    sources: Vec<Source>,
    current: Option<Source>,
    current_model: Option<String>,
    current_effort: Option<String>,
    groups: Vec<Group>,
}

fn valid(text: &str) -> bool {
    !text.trim().is_empty() && text.len() <= 512 && !text.chars().any(char::is_control)
}

impl Account {
    fn project(&self, models: bool, instance: uuid::Uuid, generation: uuid::Uuid) -> Result<Value> {
        ensure!(
            self.provider == "deepseek"
                && self.read_only
                && !self.can_manage
                && self.sources.len() <= 128
                && self.groups.len() <= 128,
            INVALID
        );
        let mut ids = HashSet::new();
        let mut rows = Vec::new();
        for source in &self.sources {
            ensure!(
                valid(&source.id)
                    && valid(&source.label)
                    && matches!(source.kind.as_str(), "account" | "api")
                    && ids.insert(&source.id),
                INVALID
            );
            rows.push(json!({"id": source.id, "name":source.label, "kind":source.kind, "canSwitch":false, "canReadQuota":false, "saved":false}));
        }
        let active = self.current.as_ref().map(|source| &source.id);
        ensure!(active.is_none_or(|id| ids.contains(id)), INVALID);
        let identity = hex::encode(Sha256::digest(serde_json::to_vec(&(
            instance, generation, &rows, &active,
        ))?));
        if models {
            let mut groups = Vec::new();
            for group in &self.groups {
                ensure!(
                    valid(&group.id) && valid(&group.name) && group.models.len() <= 1024,
                    INVALID
                );
                for model in &group.models {
                    ensure!(
                        valid(&model.id)
                            && valid(&model.name)
                            && model.efforts.len() <= 64
                            && model.efforts.iter().all(|label| valid(label))
                            && model.default_effort.as_deref().is_none_or(valid),
                        INVALID
                    );
                }
                groups.push(json!({"id":group.id, "name":group.name, "models":group.models}));
            }
            return Ok(json!({"groups":groups,"models":[],"cache":{"identity":identity}}));
        }
        Ok(
            json!({"provider":"deepseek", "readOnly":true,"canManage":false, "canSwitch":false,
            "canImport":false,"activeId":active, "accounts":rows,"modelCatalogIdentity":identity,
            "capabilities":{"quota":false,"addApi":false,"models":true}}),
        )
    }
}

#[derive(PartialEq, Eq)]
pub struct Verified {
    pub pinned: Pinned,
    pub plugin: Plugin,
    pub(super) endpoint: Endpoint,
}

pub(super) struct Reader<'a> {
    owner: &'a Verified,
    client: Client,
}

impl Reader<'_> {
    // Only this module chooses actions. Web requests never reach /mobile verbatim.
    async fn request<T: DeserializeOwned>(
        &self,
        action: &str,
        sid: Option<&str>,
        mut body: Value,
    ) -> Result<T> {
        let limit = match action {
            "detail" | "image" => 32 * 1024 * 1024,
            "list" | "projects" => 8 * 1024 * 1024,
            "identity" => 4096,
            "watch-session" => 128,
            "account" | "tasks" | "catalog" | "organization" => 1024 * 1024,
            "prediction" => 64 * 1024,
            "access" => 128 * 1024,
            "create" | "fork" | "resume" | "send" | "stop" | "respond" | "settings"
            | "work-mode" | "goal" | "compact" | "stop-task" | "rename" | "archive" => 4096,
            _ => anyhow::bail!(INVALID),
        };
        // The transport owns the wire revision, even for identity and subscriptions.
        ensure!(body.is_object() && body.get("revision").is_none(), INVALID);
        body["revision"] = json!(bridge_dsh_package::REVISION);
        // Read the credential from the registration checked for this request,
        // including the initial identity handshake.
        let candidate = self.owner.current()?;
        let mut request = json!({"action":action,"sid":sid});
        request["body"] = body;
        let post = self
            .client
            .post(format!(
                "http://127.0.0.1:{}/mobile",
                self.owner.endpoint.port
            ))
            .bearer_auth(candidate.token.as_str())
            .header("content-type", "application/json")
            .body(serde_json::to_vec(&request)?);
        // The native model list waits up to 5s on first use, bounded by
        // the plugin at 6s. Identity checks never load that catalog.
        let post = match action {
            "account" => post.timeout(Duration::from_secs(7)),
            "prediction" => post.timeout(Duration::from_secs(25)),
            // The plugin waits up to 15 seconds for stopped work to settle.
            "archive" => post.timeout(Duration::from_secs(20)),
            "compact" => post.timeout(Duration::from_secs(120)),
            _ => post,
        };
        let mut response = post.send().await.map_err(|_| anyhow::anyhow!(OFFLINE))?;
        ensure!(
            response.status() == StatusCode::OK
                && response.headers().get("content-encoding").is_none()
                && response
                    .content_length()
                    .is_none_or(|size| size <= limit as u64),
            OFFLINE
        );
        let mut bytes = Zeroizing::new(Vec::new());
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|_| anyhow::anyhow!(OFFLINE))?
        {
            ensure!(bytes.len() + chunk.len() <= limit, INVALID);
            bytes.extend_from_slice(&chunk);
        }
        self.owner.recheck()?;
        serde_json::from_slice(&bytes).map_err(|_| anyhow::anyhow!(INVALID))
    }

    async fn watch(&self, session: &str, cursor: Option<uuid::Uuid>) -> Result<uuid::Uuid> {
        let wait_ms = if cursor.is_some() { 2500 } else { 0 };
        let reply: WatchReply = self
            .request(
                "watch-session",
                Some(session),
                json!({"cursor":cursor,"waitMs":wait_ms}),
            )
            .await?;
        ensure!(reply.cursor.get_version_num() == 4, INVALID);
        Ok(reply.cursor)
    }

    pub(super) async fn list(&self) -> Result<super::Listing> {
        self.request("list", None, json!({})).await
    }

    pub(super) async fn tasks(&self, sid: &str) -> Result<super::control::TaskList> {
        self.request("tasks", Some(sid), json!({})).await
    }

    pub(super) async fn permissions(&self, sid: &str) -> Result<super::control::PermissionCatalog> {
        self.request("access", Some(sid), json!({})).await
    }

    pub(super) async fn skills(
        &self,
        sid: &str,
        include_plugins: bool,
    ) -> Result<super::control::SkillCatalog> {
        let section = if include_plugins { "plugins" } else { "skills" };
        self.request("catalog", Some(sid), json!({"section":section}))
            .await
    }

    pub(super) async fn detail(
        &self,
        sid: &str,
        before: Option<&str>,
        limit: usize,
    ) -> Result<super::Detail> {
        self.request(
            "detail",
            Some(sid),
            json!({"historyLimit":limit,"historyBefore":before}),
        )
        .await
    }

    pub(super) async fn image(
        &self,
        sid: &str,
        source: &super::ImageSource,
    ) -> Result<super::Image> {
        self.request("image", Some(sid), json!({"source":source}))
            .await
    }

    pub(super) async fn account(&self, sid: Option<&str>, models: bool) -> Result<Value> {
        let account: Account = self.request("account", sid, json!({})).await?;
        account.project(
            models,
            self.owner.pinned.instance_id,
            self.owner.generation(),
        )
    }

    pub(super) async fn projects(&self) -> Result<super::creation::Projects> {
        self.request("projects", None, json!({})).await
    }

    pub(super) async fn membership(&self, sid: &str, body: Value) -> Result<Value> {
        self.request("organization", Some(sid), body).await
    }

    pub(super) async fn create(&self, body: Value) -> Result<String> {
        let response: Value = self.request("create", None, body).await?;
        Self::created_id(response)
    }

    pub(super) async fn fork(&self, sid: &str, seq: u64) -> Result<String> {
        let response: Value = self
            .request("fork", Some(sid), json!({"messageId":seq.to_string()}))
            .await?;
        Self::created_id(response)
    }

    fn created_id(response: Value) -> Result<String> {
        ensure!(response["status"] == "ready", INVALID);
        Ok(response["result"]["id"]
            .as_str()
            .filter(|id| valid(id))
            .context(INVALID)?
            .to_owned())
    }

    pub(super) async fn active_models(&self, sid: Option<&str>) -> Result<(Value, Vec<Value>)> {
        let account: Account = self.request("account", sid, json!({})).await?;
        let instance = self.owner.pinned.instance_id;
        let generation = self.owner.generation();
        let mut panel = account.project(false, instance, generation)?;
        panel["currentModel"] = json!(account.current_model);
        panel["currentEffort"] = json!(account.current_effort);
        let source = panel["activeId"].as_str().context(CHANGED)?;
        let catalog = account.project(true, instance, generation)?;
        let mut groups = catalog["groups"]
            .as_array()
            .context(INVALID)?
            .iter()
            .filter(|group| group["id"] == source);
        let models = groups.next().context(CHANGED)?["models"]
            .as_array()
            .context(INVALID)?;
        ensure!(groups.next().is_none(), INVALID);
        let mut ids = HashSet::new();
        for row in models {
            let id = row["id"].as_str().context(INVALID)?;
            ensure!(
                ids.insert(id)
                    && id
                        .split_once('/')
                        .is_some_and(|(provider, name)| provider == source && !name.is_empty()),
                INVALID
            );
        }
        Ok((panel, models.clone()))
    }

    pub(super) async fn prediction(&self, sid: &str, body: Value) -> Result<Option<String>> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Response {
            text: String,
        }
        let response: Response = self.request("prediction", Some(sid), body).await?;
        ensure!(response.text.encode_utf16().count() <= 8192, INVALID);
        let Ok(value) = serde_json::from_str::<Value>(&response.text) else {
            return Ok(None);
        };
        Ok(value["suggestion"]
            .as_str()
            .and_then(bridge_domain::suggestion::draft)
            .map(str::to_owned))
    }

    pub(super) async fn submit(
        &self,
        sid: &str,
        command: super::control::Command,
    ) -> Result<&'static str> {
        let expected_title = command.body.get("title").cloned();
        let expected_archive = command.body.get("archived").and_then(Value::as_bool);
        let expected_mode = command.body.get("mode").cloned();
        let expected_turn = command.body["expectedTurnStartSeq"].as_u64();
        let response: Value = self
            .request(command.action, Some(sid), command.body)
            .await?;
        // A live list row can become running during prompt(). The plugin
        // reports queued in that case, after checking the native acceptance.
        match (command.action, response["status"].as_str()) {
            ("resume", Some("ready")) => Ok("ready"),
            ("send", Some("queued")) => Ok("queued"),
            ("stop", Some("accepted"))
                if expected_turn.is_some()
                    && response["turnStartSeq"].as_u64() == expected_turn =>
            {
                Ok("accepted")
            }
            ("archive", Some("accepted"))
                if response["id"] == sid
                    && expected_archive.is_some()
                    && response["archived"].as_bool() == expected_archive =>
            {
                Ok("accepted")
            }
            ("access", Some("accepted")) if expected_mode.as_ref() == response.get("mode") => {
                Ok("accepted")
            }
            ("rename", Some("confirmed"))
                if response["scope"] == "native"
                    && response["result"]["id"] == sid
                    && expected_title
                        .as_ref()
                        .is_some_and(|title| title == &response["result"]["title"]) =>
            {
                Ok("confirmed")
            }
            (
                "send" | "respond" | "settings" | "work-mode" | "goal" | "compact" | "stop-task",
                Some("accepted"),
            ) => Ok("accepted"),
            _ => anyhow::bail!(INVALID),
        }
    }
}

impl Verified {
    pub async fn watch_session(self, public_id: &str) -> Result<SessionWatch> {
        let reader = self.connect().await?;
        let session = reader.target(self.pinned.instance_id, public_id).await?.id;
        let cursor = reader.watch(&session, None).await?;
        Ok(SessionWatch {
            owner: self,
            session,
            cursor,
        })
    }

    pub fn load(pinned: &Pinned) -> Result<Self> {
        let candidate = Candidate::read(&pinned.file).context(CHANGED)?;
        ensure!(candidate.pinned == *pinned, CHANGED);
        Self::from_candidate(candidate)
    }

    pub fn load_registered(file: &std::path::Path, expected: &str) -> Result<Self> {
        let candidate = Candidate::read(file).context(CHANGED)?;
        ensure!(candidate.pinned.identity()? == expected, CHANGED);
        Self::from_candidate(candidate)
    }

    fn from_candidate(candidate: Candidate) -> Result<Self> {
        Ok(Self {
            endpoint: candidate.endpoint()?,
            pinned: candidate.pinned,
            plugin: candidate.plugin,
        })
    }

    fn current(&self) -> Result<Candidate> {
        let candidate = Candidate::read(&self.pinned.file).context(CHANGED)?;
        ensure!(
            candidate.pinned == self.pinned
                && candidate.plugin == self.plugin
                && candidate.endpoint()? == self.endpoint,
            CHANGED
        );
        Ok(candidate)
    }

    pub fn recheck(&self) -> Result<()> {
        self.current().map(drop)
    }

    pub(super) fn generation(&self) -> uuid::Uuid {
        self.endpoint.generation
    }

    pub(super) async fn connect(&self) -> Result<Reader<'_>> {
        let reader = Reader {
            owner: self,
            client: Client::builder()
                .no_proxy()
                .retry(reqwest::retry::never())
                .redirect(Policy::none())
                .timeout(Duration::from_secs(4))
                .build()?,
        };
        let identity: Identity = reader.request("identity", None, json!({})).await?;
        ensure!(
            identity.connected
                && identity.bridge_revision == bridge_dsh_package::REVISION
                && identity.plugin == self.plugin,
            CHANGED
        );
        Ok(reader)
    }

    pub async fn query(&self, models: Option<bool>) -> Result<Value> {
        let reader = self.connect().await?;
        if let Some(models) = models {
            return reader.account(None, models).await;
        }
        Ok(Value::Null)
    }
}
