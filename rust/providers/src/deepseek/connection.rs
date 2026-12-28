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
#[serde(rename_all = "camelCase")]
struct Status {
    connected: bool,
    bridge_revision: u32,
    plugin: Option<Plugin>,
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

pub struct Verified {
    pub pinned: Pinned,
    pub plugin: Option<Plugin>,
    revision: u32,
    pub(super) endpoint: Endpoint,
}

pub(super) struct Reader<'a> {
    owner: &'a Verified,
    client: Client,
    candidate: Candidate,
}

impl Reader<'_> {
    // Only this module chooses actions. Web requests never reach /mobile verbatim.
    async fn request<T: DeserializeOwned>(
        &self,
        action: &str,
        sid: Option<&str>,
        body: Value,
    ) -> Result<T> {
        let limit = match action {
            "detail" | "image" => 32 * 1024 * 1024,
            "list" => 8 * 1024 * 1024,
            "status" | "account" => 1024 * 1024,
            "resume" | "send" | "stop" | "respond" | "settings" => 4096,
            _ => anyhow::bail!(INVALID),
        };
        self.owner.recheck()?;
        let mut request = json!({"action":action,"sid":sid});
        request["body"] = body;
        let mut response = self
            .client
            .post(format!(
                "http://127.0.0.1:{}/mobile",
                self.owner.endpoint.port
            ))
            .bearer_auth(self.candidate.token.as_str())
            .header("content-type", "application/json")
            .body(serde_json::to_vec(&request)?)
            .send()
            .await
            .map_err(|_| anyhow::anyhow!(OFFLINE))?;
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

    pub(super) async fn list(&self) -> Result<super::Listing> {
        self.request("list", None, json!({})).await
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

    pub(super) async fn session_account(&self, sid: &str) -> Result<(Value, Vec<Value>)> {
        let account: Account = self.request("account", Some(sid), json!({})).await?;
        let instance = self.owner.pinned.instance_id;
        let generation = self.owner.generation();
        let panel = account.project(false, instance, generation)?;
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

    pub(super) async fn submit(
        &self,
        sid: &str,
        command: super::control::Command,
    ) -> Result<&'static str> {
        let response: Value = self
            .request(command.action, Some(sid), command.body)
            .await?;
        // A live list row can become running during prompt(). The plugin
        // reports queued in that case, after checking the native acceptance.
        match (command.action, response["status"].as_str()) {
            ("resume", Some("ready")) => Ok("ready"),
            ("send", Some("queued")) => Ok("queued"),
            ("send" | "respond" | "stop" | "settings", Some("accepted")) => Ok("accepted"),
            _ => anyhow::bail!(INVALID),
        }
    }
}

impl Verified {
    pub fn load(pinned: &Pinned) -> Result<Self> {
        let candidate = Candidate::read(&pinned.file).context(CHANGED)?;
        ensure!(candidate.pinned == *pinned, CHANGED);
        Ok(Self {
            endpoint: candidate.endpoint()?,
            pinned: candidate.pinned,
            plugin: candidate.plugin,
            revision: candidate.revision,
        })
    }

    fn current(&self) -> Result<Candidate> {
        let candidate = Candidate::read(&self.pinned.file).context(CHANGED)?;
        ensure!(
            candidate.pinned == self.pinned
                && candidate.plugin == self.plugin
                && candidate.revision == self.revision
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
            candidate: self.current()?,
            client: Client::builder()
                .no_proxy()
                .retry(reqwest::retry::never())
                .redirect(Policy::none())
                .timeout(Duration::from_secs(4))
                .build()?,
        };
        let status: Status = reader.request("status", None, json!({})).await?;
        ensure!(
            status.connected
                && status.bridge_revision == self.revision
                && self
                    .plugin
                    .as_ref()
                    .is_none_or(|plugin| status.plugin.as_ref() == Some(plugin)),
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
