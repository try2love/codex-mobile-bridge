//! Source-scoped access to the already running language service. Only the
//! daemon's own discovery record supplies the handshake. Its UI port is never
//! an RPC destination.
use super::{
    Commands, Interaction, MessageFiles, Observation, PreparedMessage, SURFACES, Store, WorkMode,
    catalog, side_chat,
};
use anyhow::{Context, Result, ensure};
use bridge_domain::AntigravityModel;
use serde_json::{Value, json};
use std::time::Duration;
use zeroize::Zeroizing;

#[cfg(any(windows, target_os = "linux"))]
mod discovery;

#[derive(PartialEq, Eq)]
pub(super) struct Endpoint {
    #[cfg(any(windows, target_os = "linux"))]
    server: bridge_platform::antigravity::Server,
    port: u16,
    token: Zeroizing<String>,
}

#[derive(PartialEq, Eq)]
pub struct NativeSession {
    endpoint: Endpoint,
    identity: String,
    surface: &'static str,
    session: String,
    pub(super) native_id: String,
    pub(super) side_project: Option<bridge_platform::LocalDirectoryIdentity>,
    pub(super) side_parent: Option<String>,
    archived: bool,
    cwd: String,
}

impl Store {
    pub(super) fn native_endpoint(&self, surface: &str) -> Result<Endpoint> {
        let (_, _, folder) = SURFACES
            .iter()
            .find(|(key, _, _)| *key == surface)
            .context("来源无效")?;
        #[cfg(any(windows, target_os = "linux"))]
        {
            discovery::endpoint(&self.root, folder)
        }
        #[cfg(not(any(windows, target_os = "linux")))]
        {
            let _ = folder;
            anyhow::bail!("当前系统暂不可核验原生服务")
        }
    }

    pub fn native_session(
        &self,
        id: &str,
        expected_surface: Option<&str>,
    ) -> Result<NativeSession> {
        let identity = self.identity()?;
        let item = self.target(id)?;
        let (surface, _, _) = SURFACES
            .into_iter()
            .find(|(key, _, _)| item.summary["surfaceDirKey"] == *key)
            .context("来源不可用")?;
        ensure!(
            expected_surface.is_none_or(|expected| expected == surface),
            "会话来源已变化"
        );
        let endpoint = self.native_endpoint(surface)?;
        let side_parent = self
            .side
            .as_ref()
            .filter(|s| s.id() == id)
            .map(|s| s.parent.clone());
        let side_project = side_chat::project(&item, side_parent.as_deref());
        ensure!(
            side_parent.is_none() || side_project.is_some(),
            "侧边聊天的项目已变化"
        );
        ensure!(self.identity()? == identity, "会话目录已变化");
        Ok(NativeSession {
            endpoint,
            identity,
            surface,
            session: id.to_owned(),
            native_id: item.cid,
            side_parent,
            side_project,
            archived: item.summary["archived"] != false,
            cwd: item.summary["cwd"].as_str().context("会话目录无效")?.into(),
        })
    }
}

impl NativeSession {
    pub fn recheck(&self, store: &Store) -> Result<()> {
        ensure!(
            &store.native_session(&self.session, Some(self.surface))? == self,
            "原生会话已变化"
        );
        Ok(())
    }

    pub async fn catalog(&self) -> Result<Value> {
        let result = self.rpc("GetUserStatus", json!({})).await?;
        catalog::project(&result["userStatus"], self.surface, &self.identity)
    }

    pub async fn resolve_model(
        &self,
        account: &str,
        model: &str,
        effort: &str,
    ) -> Result<AntigravityModel> {
        ensure!(self.controllable());
        catalog::resolve(&self.catalog().await?, account, model, effort)
    }

    /// The native service and the persisted root conversation must both be idle.
    /// Missing columns in older databases still allow browsing and cancellation.
    pub fn verify_idle(&self, store: &Store) -> Result<()> {
        self.recheck(store)?;
        ensure!(self.controllable());
        let (_, root) = store
            .roots()?
            .into_iter()
            .find(|(key, _)| *key == self.surface)
            .context("会话来源已变化")?;
        let db = super::database(&root)?;
        let mut query = db.prepare("SELECT not_fully_idle,status FROM conversation_summaries WHERE conversation_id=?1 LIMIT 2")?;
        let mut rows = query.query([&self.native_id])?;
        let Some(row) = rows.next()? else {
            // Side questions can have a transcript but no database row. Their
            // own current trajectory and its verified parent supply the gate.
            ensure!(self.side_parent.is_some(), "缺少原生会话状态");
            return Ok(());
        };
        ensure!(
            row.get::<_, i64>(0)? == 0 && row.get::<_, String>(1)? == "CASCADE_RUN_STATUS_IDLE"
        );
        ensure!(rows.next()?.is_none(), "原生会话不唯一");
        Ok(())
    }

    pub fn controllable(&self) -> bool {
        !self.archived
    }

    pub async fn account_identity(&self) -> Result<String> {
        let result = self.rpc("GetUserStatus", json!({})).await?;
        catalog::account_identity(&result["userStatus"], self.surface, &self.identity)
    }

    pub async fn observe(&self) -> Result<Observation> {
        ensure!(self.controllable());
        let result = self
            .rpc(
                "GetAllCascadeTrajectories",
                json!({"exclude_subtrajectories":false}),
            )
            .await?;
        let mut state = Observation::from_native(&result, self.surface, &self.native_id)?;
        state.side_chats = self.side_chats(&result)?;
        Ok(state)
    }

    pub async fn last_completion(
        &self,
        probe: &super::CompletionProbe,
        state: &Observation,
    ) -> Result<i64> {
        ensure!(self.controllable() && probe.matches(state));
        let value = self
            .rpc(
                "GetCascadeTrajectorySteps",
                json!({
                    "cascadeId":self.native_id,"stepOffset":probe.last_step(),
                }),
            )
            .await?;
        probe.completed_at(&value).context("原生末步已变化")
    }

    pub async fn commands(&self, model: Option<&str>) -> Result<Commands> {
        ensure!(self.controllable());
        let mut payload = json!({"cascadeId":self.native_id,"enablePersonal":true});
        if !self.cwd.is_empty() {
            let path = std::path::Path::new(&self.cwd);
            ensure!(path.is_absolute() && path.parent().is_some());
            bridge_platform::inspect_local_directory(path)?;
            let uri =
                url::Url::from_file_path(path).map_err(|_| anyhow::anyhow!("项目地址不可用"))?;
            payload["workspaceUris"] = json!([uri.as_str()]);
        }
        if let Some(native) = model {
            payload["cascadeConfig"] = json!({"plannerConfig":{"requestedModel":{"model":native}}});
        }
        Commands::parse(self.rpc("GetSlashCommands", payload).await?)
    }

    pub fn prepare_message(
        &self,
        text: &str,
        plugins: &[String],
        mode: WorkMode,
        selection: Option<AntigravityModel>,
        commands: Option<&Commands>,
        files: MessageFiles,
    ) -> Result<PreparedMessage> {
        ensure!(self.controllable());
        PreparedMessage::new(
            &self.session,
            text,
            plugins,
            mode,
            selection,
            commands,
            files,
        )
    }

    pub async fn send_message(&self, prepared: PreparedMessage) -> Result<()> {
        ensure!(self.controllable() && prepared.session == self.session);
        let mut body = json!({"cascade_id":self.native_id,"items":prepared.items});
        if !prepared.media.is_empty() {
            body["media"] = Value::Array(prepared.media);
        }
        if let Some(model) = prepared.selection {
            body["cascade_config"] =
                json!({"planner_config":{"requested_model":{"model":model.native}}});
        }
        self.rpc("SendUserCascadeMessage", body).await.map(drop)
    }

    pub async fn answer(
        &self,
        interaction: &Interaction,
        decision: &str,
        answers: &Value,
    ) -> Result<()> {
        ensure!(self.controllable());
        let payload = interaction.response(self.surface, &self.native_id, decision, answers)?;
        self.rpc("HandleCascadeUserInteraction", payload)
            .await
            .map(drop)
    }

    pub async fn cancel(&self, tree: bool) -> Result<()> {
        ensure!(self.controllable());
        let (method, body) = if tree {
            (
                "ForceStopCascadeTree",
                json!({"conversationId":self.native_id}),
            )
        } else {
            (
                "CancelCascadeInvocation",
                json!({"cascade_id":self.native_id,"kill_background_tasks":true}),
            )
        };
        self.rpc(method, body).await.map(drop)
    }

    pub(super) async fn rpc(&self, method: &'static str, body: Value) -> Result<Value> {
        self.endpoint.rpc(method, body).await
    }
}

impl Endpoint {
    pub(super) async fn rpc(&self, method: &'static str, body: Value) -> Result<Value> {
        use reqwest::{Client, header::HeaderValue};
        let client = Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .timeout(Duration::from_secs(8))
            .build()?;
        let mut token = HeaderValue::from_str(&self.token)?;
        token.set_sensitive(true);
        let url = format!(
            "http://127.0.0.1:{}/exa.language_server_pb.LanguageServerService/{method}",
            self.port
        );
        let mut response = client
            .post(url)
            .header("Content-Type", "application/json")
            .header("x-codeium-csrf-token", token)
            .body(serde_json::to_vec(&body)?)
            .send()
            .await?;
        ensure!(
            response.status() == reqwest::StatusCode::OK,
            "原生服务未确认操作"
        );
        let limit = if method == "GetCascadeTrajectorySteps" {
            1024 * 1024
        } else {
            8 * 1024 * 1024
        };
        let mut bytes = Zeroizing::new(Vec::new());
        while let Some(chunk) = response.chunk().await? {
            ensure!(bytes.len() + chunk.len() <= limit, "原生回复过大");
            bytes.extend_from_slice(&chunk);
        }
        let result: Value = serde_json::from_slice(&bytes)?;
        ensure!(
            result.is_object() && result.get("error").is_none() && result["success"] != false,
            "原生回复无效"
        );
        Ok(result)
    }
}
