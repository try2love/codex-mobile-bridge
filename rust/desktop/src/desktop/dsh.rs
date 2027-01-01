//! The existing DSH panel selects a local plugin. Binding and account reads
//! are independent of the Gateway's mobile enablement and write capabilities.
use bridge_providers::deepseek as identity;
#[cfg(test)]
mod tests;

use super::Console;
use crate::client_profiles::{check_default_home, directory_identity};
use crate::verified_path::directory_metadata;
use anyhow::{Context, Result, bail, ensure};
use bridge_platform::LocalDirectoryIdentity;
use bridge_storage::Directory;
use identity::{CHANGED, Pinned, Verified};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use tokio::sync::Mutex;
use uuid::Uuid;

const FILE: &str = "dsh-binding.json";
const CHOOSE: &str = "请重新选择 Harness 插件文件或目录";
const READ_ONLY: &str = "手动绑定的 Harness 接入仅支持读取，请在原客户端管理账号";
const TTL: Duration = Duration::from_secs(300);

#[derive(Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Registration {
    revision: Uuid,
    binding: Option<Pinned>,
}

impl Registration {
    fn plugin_status(&self) -> Value {
        let available = bridge_dsh_package::VERSION;
        match &self.binding {
            None => json!({"available":available,"state":"unbound"}),
            Some(binding) => binding
                .plugin_status()
                .unwrap_or_else(|_| json!({"available":available,"state":"unverified"})),
        }
    }

    fn read(directory: &Directory) -> Result<Self> {
        let path = directory.root().join(FILE);
        if directory_metadata(&path)?.is_none() {
            return Ok(Self::default());
        }
        let parent = directory_identity(directory.root())?;
        identity::private_json(&path, &parent).context("Harness 绑定记录不可用")
    }

    fn publish(directory: &Directory, binding: Option<Pinned>) -> Result<()> {
        let value = Self {
            revision: Uuid::new_v4(),
            binding,
        };
        let bytes = serde_json::to_vec(&value)?;
        ensure!(bytes.len() <= 16384, "Harness 绑定路径过长");
        bridge_storage::replace(&directory.root().join(FILE), &bytes)
    }
}

pub(crate) fn bound_home(directory: &Directory) -> Result<Option<PathBuf>> {
    Ok(Registration::read(directory)?.binding.map(|item| item.home))
}

pub(super) fn require_native(directory: &Directory) -> Result<()> {
    ensure!(Registration::read(directory)?.binding.is_none(), READ_ONLY);
    Ok(())
}

pub(super) fn binding_status(directory: &Directory) -> Result<(Value, Value)> {
    let saved = Registration::read(directory)?;
    let plugin = saved.plugin_status();
    let binding = saved.binding.map_or(
        Value::Null,
        |binding| json!({"file":binding.file,"revision":saved.revision}),
    );
    Ok((binding, plugin))
}

pub(crate) fn project_client(directory: &Directory, clients: &mut Vec<Value>) -> Value {
    let registration = Registration::read(directory);
    let plugin = match &registration {
        Ok(saved) => saved.plugin_status(),
        Err(_) => json!({"available":bridge_dsh_package::VERSION,"state":"unverified"}),
    };
    if matches!(&registration, Ok(value) if value.binding.is_none()) {
        return plugin;
    }
    let reason = if registration.is_ok() {
        READ_ONLY
    } else {
        "Harness 绑定记录不可用"
    };
    let mut row = json!({"id":"deepseek","name":"DeepSeek Harness", "kind":"desktop",
        "bindingMode":"manual","installed":false,"configured":true,"enabled":false,
        "connected":false,"running":false,"selectable":false,"canQuitDesktop":false,
        "connectionState":"idle","reason":reason,"description":"DeepSeek Harness",
        "capabilities":{"accounts":true,"management":false,"create":false}});
    if let Some(existing) = clients.iter_mut().find(|client| client["id"] == "deepseek") {
        row["installed"] = existing["installed"].clone();
        *existing = row;
    } else {
        clients.push(row);
    }
    plugin
}

#[derive(Deserialize)]
#[serde(tag = "action", deny_unknown_fields)]
enum Request {
    #[serde(rename = "export-deepseek-plugin")]
    Export { destination: PathBuf },
    #[serde(rename = "scan-deepseek-plugins")]
    Scan { home: PathBuf },
    #[serde(rename = "preview-deepseek-plugin")]
    Preview { file: PathBuf },
    #[serde(rename = "bind-deepseek-plugin", rename_all = "camelCase")]
    Bind {
        file: PathBuf,
        instance_id: Uuid,
        ticket: Uuid,
    },
    #[serde(rename = "unbind-deepseek-plugin")]
    Unbind { revision: Uuid },
}

pub(super) fn is_plugin_action(value: &Value) -> bool {
    matches!(
        value["action"].as_str(),
        Some(
            "export-deepseek-plugin"
                | "scan-deepseek-plugins"
                | "preview-deepseek-plugin"
                | "bind-deepseek-plugin"
                | "unbind-deepseek-plugin"
        )
    )
}

pub(super) fn is_default_account(value: &Value) -> bool {
    matches!(value["action"].as_str(), Some("accounts" | "account"))
        && value["provider"] == "deepseek"
        && value.get("entry").is_none_or(|id| id == "deepseek")
}

// A path string from the WebView alone never authorizes a directory write,
// directory scan or access to a plugin's private connection material.
enum Grant {
    Export(PathBuf, LocalDirectoryIdentity),
    Scan(PathBuf, LocalDirectoryIdentity),
    Candidates(Vec<Pinned>),
    Review {
        ticket: Uuid,
        previous: Uuid,
        target: Verified,
    },
}

#[derive(Default)]
pub(super) struct Panel {
    grant: Mutex<Option<(Instant, Grant)>>,
}

impl Panel {
    pub(super) async fn select(&self, kind: &str, path: &Path) -> Result<()> {
        let mut grant = self.grant.lock().await;
        *grant = None;
        let selected = match kind {
            "dsh-export" => Grant::Export(path.to_owned(), directory_identity(path)?),
            "dsh-scan" => Grant::Scan(path.to_owned(), directory_identity(path)?),
            "dsh-binding" => Grant::Candidates(vec![Pinned::read(path)?]),
            _ => bail!(CHOOSE),
        };
        *grant = Some((Instant::now(), selected));
        Ok(())
    }
}

impl Console {
    pub(super) async fn dsh_action(&self, value: Value) -> Result<Value> {
        let request: Request = serde_json::from_value(value).context("Harness 插件操作无效")?;
        let mut grant = self.dsh.grant.lock().await;
        if let Request::Unbind { revision } = request {
            let _write = self.acquire_write_gate().await;
            let _lock = self.directory.lock()?;
            let saved = Registration::read(&self.directory)?;
            ensure!(
                saved.binding.is_some() && saved.revision == revision,
                CHANGED
            );
            Registration::publish(&self.directory, None)?;
            *grant = None;
            return Ok(json!({"bound":false}));
        }
        let (created, selected) = grant.take().context(CHOOSE)?;
        ensure!(created.elapsed() < TTL, CHOOSE);
        match (request, selected) {
            (Request::Export { destination }, Grant::Export(selected, identity)) => {
                ensure!(destination == selected, CHOOSE);
                let write = self.acquire_write_gate().await;
                tokio::task::spawn_blocking(move || {
                    let _guard = write;
                    ensure!(directory_identity(&selected)? == identity, CHOOSE);
                    bridge_dsh_package::export(&selected)
                })
                .await?
            }
            (Request::Scan { home }, Grant::Scan(selected, identity)) => {
                ensure!(home == selected, CHOOSE);
                let candidates = tokio::task::spawn_blocking(move || {
                    ensure!(directory_identity(&selected)? == identity, CHOOSE);
                    let candidates = identity::discover(&selected)?;
                    ensure!(directory_identity(&selected)? == identity, CHOOSE);
                    Ok::<_, anyhow::Error>(candidates)
                })
                .await??;
                let rows: Vec<_> = candidates
                    .iter()
                    .map(|item| json!({"file":item.file,"profile":item.profile}))
                    .collect();
                *grant = Some((Instant::now(), Grant::Candidates(candidates)));
                Ok(json!({"candidates":rows}))
            }
            (Request::Preview { file }, Grant::Candidates(candidates)) => {
                let pinned = candidates
                    .iter()
                    .find(|item| item.file == file)
                    .context(CHOOSE)?;
                let previous = Registration::read(&self.directory)?.revision;
                let target = Verified::load(pinned)?;
                target.query(None).await?;
                let ticket = Uuid::new_v4();
                let preview = json!({"file": file, "profile":pinned.profile,"home":pinned.home,
                    "instanceId":pinned.instance_id,"plugin":target.plugin, "ticket":ticket});
                *grant = Some((
                    Instant::now(),
                    Grant::Review {
                        ticket,
                        previous,
                        target,
                    },
                ));
                Ok(preview)
            }
            (
                Request::Bind {
                    file,
                    instance_id,
                    ticket,
                },
                Grant::Review {
                    ticket: expected,
                    previous,
                    target,
                },
            ) => {
                ensure!(
                    ticket == expected
                        && file == target.pinned.file
                        && instance_id == target.pinned.instance_id,
                    CHANGED
                );
                let _write = self.acquire_write_gate().await;
                target.query(None).await?;
                let _lock = self.directory.lock()?;
                ensure!(
                    Registration::read(&self.directory)?.revision == previous,
                    CHANGED
                );
                check_default_home(
                    &self.directory,
                    self.legacy_data_dir.as_deref(),
                    &target.pinned.home,
                )?;
                #[cfg(windows)]
                self.native_accounts.before_manual_binding()?;
                target.recheck()?;
                ensure!(created.elapsed() < TTL, CHANGED);
                Registration::publish(&self.directory, Some(target.pinned))?;
                Ok(json!({"bound":true}))
            }
            _ => bail!(CHOOSE),
        }
    }

    pub(super) async fn dsh_account(&self, request: &Value) -> Result<Option<Value>> {
        let saved = Registration::read(&self.directory)?;
        let Some(binding) = saved.binding else {
            return Ok(None);
        };
        let models = request["action"] == "account";
        let fields = request.as_object().context(READ_ONLY)?;
        ensure!(
            fields.keys().all(
                |key| matches!(key.as_str(), "action" | "provider" | "entry")
                    || if models {
                        key == "refresh" && request[key].is_boolean()
                    } else {
                        key == "operation"
                    }
            ) && (models || request["operation"] == "list"),
            READ_ONLY
        );
        let _permit = self
            .status_reads
            .try_acquire()
            .context("本机读取请求过多，请稍后重试")?;
        let result = async {
            let target = Verified::load(&binding)?;
            target.query(Some(models)).await
        }
        .await;
        ensure!(
            Registration::read(&self.directory)?.revision == saved.revision,
            CHANGED
        );
        match result {
            Ok(value) => Ok(Some(value)),
            Err(e) if models => Err(e),
            Err(_) => Ok(Some(
                json!({"provider":"deepseek","readOnly":true,"canSwitch":false,
                "accounts":[],"message":"请在原客户端重新加载 Harness 插件或重新绑定",
                "capabilities":{"quota":false,"addApi":false,"models":false}}),
            )),
        }
    }
}
