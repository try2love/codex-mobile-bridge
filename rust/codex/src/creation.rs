//! Creation uses a verified native client and a separate durable host receipt.
use crate::{
    Codex, ConnectedRuntime, LocalRuntime,
    app_server::AppServerError,
    app_server_stdio::StdioRequestError,
    catalog::creation::{self, CreationCatalog},
};
use anyhow::{Context, Result, ensure};
use async_trait::async_trait;
use bridge_domain::Source;
use bridge_platform::verified_path::directory_identity;
use serde_json::{Value, json};
use std::{path::Path, time::Duration};
use uuid::Uuid;

pub struct CliDirectory {
    pub key: String,
    pub name: String,
    pub cwd: String,
    pub object_id: String,
    home: bridge_platform::LocalDirectoryIdentity,
}

impl CliDirectory {
    /// Called on the target. A project key is only resolvable by re-enumerating
    /// this user's CLI index and inspecting the same directory object again.
    pub async fn discover(
        codex: &Codex,
        home: &Path,
        target: [u8; 32],
        key: &[u8; 32],
    ) -> Result<Vec<Self>> {
        use hmac::{Hmac, Mac};
        let root = directory_identity(home)?;
        #[cfg(unix)]
        ensure!(home == Path::new(&root.canonical_path), "未能核对目标目录");
        let mut scope = Hmac::<sha2::Sha256>::new_from_slice(key)?;
        scope.update(b"bridge-remote-cli-project-v1");
        scope.update(&target);
        scope.update(&serde_json::to_vec(&(
            &root.canonical_path,
            &root.object_id,
        ))?);
        let mut projects = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for cwd in codex.cli_project_directories().await? {
            let path = Path::new(&cwd);
            let Some(name) = path.file_name().and_then(|value| value.to_str()) else {
                continue;
            };
            if name.trim().is_empty() || cwd.chars().any(char::is_control) || name.len() > 1024 {
                continue;
            }
            let Ok(identity) = directory_identity(path) else {
                continue;
            };
            #[cfg(unix)]
            if identity.canonical_path != cwd {
                continue;
            }
            if !seen.insert(identity.object_id.clone()) {
                continue;
            }
            let mut hash = scope.clone();
            hash.update(&serde_json::to_vec(&(
                &identity.canonical_path,
                &identity.object_id,
            ))?);
            projects.push(Self {
                key: hex::encode(hash.finalize().into_bytes()),
                name: name.to_owned(),
                cwd: identity.canonical_path,
                object_id: identity.object_id,
                home: root.clone(),
            });
        }
        ensure!(directory_identity(home)? == root, "Codex 目录已变化");
        Ok(projects)
    }

    pub fn verify(&self) -> Result<()> {
        ensure!(
            directory_identity(Path::new(&self.home.canonical_path))? == self.home,
            "Codex 目录已变化"
        );
        let current = directory_identity(Path::new(&self.cwd))?;
        ensure!(
            current.canonical_path == self.cwd && current.object_id == self.object_id,
            "项目目录身份已变化"
        );
        Ok(())
    }
}

#[async_trait]
pub trait CreationSession: Send {
    async fn request(&mut self, method: &str, params: Value) -> Result<Value, StdioRequestError>;
    async fn catalog(
        &mut self,
        _scope: &str,
        _cwd: Option<&Path>,
    ) -> anyhow::Result<CreationCatalog> {
        anyhow::bail!("新建模型目录需要已核验的 Codex owner")
    }
    async fn close(self: Box<Self>) -> Result<(), StdioRequestError>;
}

pub struct OwnerSession {
    pub runtime: LocalRuntime,
    pub connection: ConnectedRuntime,
}

impl OwnerSession {
    async fn verify(&self) -> anyhow::Result<()> {
        let owner = self
            .connection
            .owner
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("Codex owner 未核验"))?;
        self.runtime
            .verify_owner(&self.connection.client, owner)
            .await?;
        Ok(())
    }
}

#[async_trait]
impl CreationSession for OwnerSession {
    async fn request(&mut self, method: &str, params: Value) -> Result<Value, StdioRequestError> {
        self.verify()
            .await
            .map_err(|e| StdioRequestError::NotSent(e.to_string()))?;
        let client = &self.connection.client;
        let response = client
            .request(
                client.generation(),
                method,
                params,
                Duration::from_secs(30),
                None,
            )
            .await
            .map_err(|error| match error {
                AppServerError::InvalidArgument(_)
                | AppServerError::NotSent(_)
                | AppServerError::StaleGeneration { .. } => {
                    StdioRequestError::NotSent("创建连接已失效".into())
                }
                _ => StdioRequestError::Unknown("Codex 创建结果未确认".into()),
            })?;
        self.verify()
            .await
            .map_err(|e| StdioRequestError::Unknown(e.to_string()))?;
        Ok(response)
    }

    async fn catalog(
        &mut self,
        scope: &str,
        cwd: Option<&Path>,
    ) -> anyhow::Result<CreationCatalog> {
        creation::read(&self.runtime, &self.connection, scope, cwd).await
    }

    async fn close(self: Box<Self>) -> Result<(), StdioRequestError> {
        self.connection.client.close().await;
        Ok(())
    }
}

pub fn confirmed_provider<'a>(result: &'a Value, cwd: &Path) -> Result<&'a str> {
    ensure!(
        result["thread"]["historyMode"] == "paginated"
            && result["thread"]["turns"]
                .as_array()
                .is_some_and(Vec::is_empty),
        "thread/start 未确认新线程的分页历史"
    );
    let provider = result["thread"]["modelProvider"]
        .as_str()
        .filter(|name| {
            !name.trim().is_empty() && name.len() <= 256 && !name.chars().any(char::is_control)
        })
        .context("thread/start 未返回有效的 provider")?;
    ensure!(
        result["modelProvider"] == provider,
        "thread/start 接入不一致"
    );
    let expected = cwd.canonicalize()?;
    for path in [&result["cwd"], &result["thread"]["cwd"]] {
        let path = Path::new(path.as_str().context("Codex 未确认创建目录")?);
        ensure!(
            path.is_absolute() && path.canonicalize()? == expected,
            "新建会话目录已变化"
        );
    }
    Ok(provider)
}

/// Only a freshly recorded thread may receive the one metadata write. Recovery
/// after an interrupted request verifies the recorded ID without repeating it.
pub struct EmptyThread<'a> {
    pub id: Uuid,
    pub cwd: &'a Path,
    pub title: &'a str,
    pub project: Option<&'a str>,
    pub directory_identity: Option<&'a str>,
}

impl EmptyThread<'_> {
    fn check_directory(&self, path: &Path) -> Result<()> {
        ensure!(path.is_absolute(), "新线程未返回绝对目录");
        if let Some(expected) = self.directory_identity {
            let identity = bridge_platform::inspect_local_directory(path)?;
            ensure!(identity.object_id == expected, "新线程目录对象已变化");
        }
        let expected = self.cwd.canonicalize()?;
        ensure!(
            self.directory_identity.is_some() || expected == self.cwd,
            "新线程目录已重定向"
        );
        ensure!(path.canonicalize()? == expected, "新线程工作目录不一致");
        Ok(())
    }

    fn check_identity(&self, thread: &Value) -> Result<()> {
        ensure!(thread["id"] == self.id.to_string(), "新线程标识不一致");
        ensure!(
            thread["projectId"] == json!(self.project),
            "新线程项目不一致"
        );
        self.check_directory(Path::new(
            thread["cwd"].as_str().context("缺少新线程工作目录")?,
        ))
    }

    async fn read(&self, session: &mut dyn CreationSession) -> Result<Value> {
        let response = session
            .request(
                "thread/read",
                json!({"threadId":self.id,"includeTurns":false}),
            )
            .await
            .map_err(|_| anyhow::anyhow!("无法读取新建线程"))?;
        let thread = &response["thread"];
        self.check_identity(thread)?;
        ensure!(
            thread["historyMode"] == "paginated"
                && thread["turns"].as_array().is_some_and(Vec::is_empty),
            "新线程未确认分页历史"
        );
        Ok(thread.clone())
    }

    pub async fn finish(
        &self,
        session: &mut dyn CreationSession,
        materialize: bool,
    ) -> Result<String> {
        if materialize {
            let (method, params) = if self.title.is_empty() {
                let thread = self.read(session).await?;
                let section = match thread.get("section").context("新线程缺少分区状态")? {
                    Value::Null => None,
                    section => Some(
                        section["id"]
                            .as_str()
                            .filter(|id| !id.trim().is_empty())
                            .context("原生分区标识无效")?,
                    ),
                };
                (
                    "thread/section/move",
                    json!({"threadId":self.id,"sectionId":section}),
                )
            } else {
                (
                    "thread/name/set",
                    json!({"threadId":self.id,"name":self.title}),
                )
            };
            self.check_directory(self.cwd)?;
            let reply = session
                .request(method, params)
                .await
                .map_err(|_| anyhow::anyhow!("新线程元数据写入尚未确认"))?;
            crate::app_server::verify_empty_reply(&reply)?;
        }
        let thread = self.read(session).await?;
        let name = thread.get("name").context("新线程缺少名称状态")?;
        ensure!(
            name == self.title || (name.is_null() && self.title.is_empty()),
            "新线程标题不一致"
        );
        // Metadata always contains an empty turns array, even after the first message.
        let page = session
            .request("thread/turns/list", crate::turns::latest_params(self.id))
            .await
            .map_err(|_| anyhow::anyhow!("无法核验新线程的回合记录"))?;
        ensure!(
            page["data"].as_array().is_some_and(Vec::is_empty) && page["nextCursor"].is_null(),
            "未能核验空历史"
        );
        let provider = thread["modelProvider"]
            .as_str()
            .filter(|name| !name.trim().is_empty())
            .context("新线程未确认接入")?;
        Ok(provider.to_owned())
    }

    pub async fn verify_index(&self, home: &Path, source: Source, provider: &str) -> Result<()> {
        let row = Codex::new(home.to_owned()).provenance(self.id).await?;
        ensure!(
            row.source == source && row.provider == provider,
            "原生索引的会话来源或接入不一致"
        );
        self.check_directory(Path::new(row.cwd.as_str()))
    }
}
