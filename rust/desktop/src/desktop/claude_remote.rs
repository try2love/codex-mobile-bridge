//! Explicit desktop control is separate from saved history and local account ownership.
use super::{
    ClaudeTarget, Console, Transport, finish_claude_receipt, reserve_claude_receipt,
    valid_claude_guard,
};
use crate::remote::claude::{Endpoint, Registration};
use anyhow::{Context, Result, bail, ensure};
use bridge_providers::claude_control::{Command, Reply};
use bridge_storage::{ClaudeOperationReceipt as Receipt, CreationReservation};
use bridge_transport::ClaudeChannel;
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{collections::HashMap, sync::Arc};
use tokio::{sync::Mutex, task::JoinSet};
use uuid::Uuid;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    target: ClaudeTarget,
    id: String,
    command: Command,
}

struct Owner {
    registration: Registration,
    mapped: Option<String>,
    open_operation: Uuid,
    generation: Uuid,
    channel: ClaudeChannel,
}

type Slot = Arc<Mutex<Option<Owner>>>;

#[derive(Clone, Default)]
pub(super) struct Sessions(Arc<Mutex<HashMap<String, Slot>>>);

impl Sessions {
    pub async fn drain(&self, tasks: &mut JoinSet<Result<()>>) {
        for (_, slot) in self.0.lock().await.drain() {
            tasks.spawn(async move {
                if let Some(owner) = slot.lock().await.take() {
                    owner.channel.close().await?;
                }
                Ok(())
            });
        }
    }

    async fn slot(&self, id: &str, opening: bool) -> Result<Slot> {
        let mut sessions = self.0.lock().await;
        if opening {
            sessions.retain(|_, slot| {
                Arc::strong_count(slot) > 1 || slot.try_lock().is_ok_and(|owner| owner.is_some())
            });
            if !sessions.contains_key(id) {
                ensure!(sessions.len() < 8, "请先关闭其他远端 Claude 会话");
                sessions.insert(id.to_owned(), Slot::default());
            }
        }
        sessions
            .get(id)
            .cloned()
            .context("请先显式恢复所选远端会话")
    }
}

impl Console {
    pub(super) async fn claude_endpoint(&self, target: &ClaudeTarget) -> Result<Endpoint> {
        let home = match target.transport {
            Transport::Ssh => Some(self.selected_codex_home()?),
            Transport::Wsl => None,
        };
        self.remote
            .claude_endpoint(target, home, self.local_profiles())
            .await
    }

    pub(super) async fn verify_claude_registration(
        &self,
        registration: &Registration,
        mapped: Option<&str>,
    ) -> Result<()> {
        registration.check(self.local_profiles(), mapped).await?;
        match registration {
            Registration::Ssh(home, _) => ensure!(
                self.selected_codex_home()?.canonicalize()? == *home,
                "受管 SSH 配置已切换"
            ),
            #[cfg(windows)]
            Registration::Wsl(_) => (),
        }
        Ok(())
    }

    pub(super) async fn claude_remote_session(&self, value: Value) -> Result<Value> {
        let Request {
            target,
            id,
            command,
        } = serde_json::from_value(value).context("远端 Claude 请求无效")?;
        ensure!(
            id.len() <= 512 && id.starts_with("claude:remote-"),
            "Claude 会话标识无效"
        );
        command.validate()?;
        ensure!(
            !matches!(command, Command::PreviewProject { .. }),
            "远端 Claude 请求无效"
        );
        let write = command.write();
        let mutating = write.is_some() || matches!(command, Command::Close { .. });
        let _write = if mutating {
            Some(self.acquire_write_gate().await)
        } else {
            None
        };
        let _permit = self.remote.claude_slot(&target, mutating)?;
        let endpoint = self.claude_endpoint(&target).await?;
        let native = bridge_transport::claude_session_id(&endpoint.scope, &id)?;
        if let Command::Create { operation_id, .. } = &command {
            ensure!(*operation_id != native, "请选择新的会话编号");
            return self.create_remote_claude(endpoint, &id, &command).await;
        }
        let resume = matches!(command, Command::Resume { .. });
        let mut owners = None;
        if !matches!(command, Command::Preview {}) {
            let slot = self.claude_remote.slot(&id, resume).await?;
            let guard = slot.lock_owned().await;
            if let Some(generation) = command.generation() {
                let owner = guard.as_ref().context("远端 Claude 已断开")?;
                ensure!(
                    owner.generation == generation && owner.registration == endpoint.registration,
                    "远端 Claude 会话或执行者已变化"
                );
                self.verify_claude_registration(&owner.registration, owner.mapped.as_deref())
                    .await?;
            }
            owners = Some(guard);
        }
        let fingerprint: [u8; 32] =
            Sha256::digest(serde_json::to_vec(&("claude-control-v1", &id, &command))?).into();
        if let Some((kind, operation)) = write {
            match reserve_claude_receipt(
                self.receipts.clone(),
                native,
                operation,
                kind,
                fingerprint,
            )
            .await?
            {
                Receipt::Reserved => (),
                Receipt::Accepted => {
                    if resume
                        && let Some(owner) = owners.as_deref().and_then(Option::as_ref)
                        && owner.open_operation == operation
                        && owner.registration == endpoint.registration
                    {
                        self.verify_claude_registration(
                            &owner.registration,
                            owner.mapped.as_deref(),
                        )
                        .await?;
                        return Ok(
                            json!({"status":"ready", "replayed":true, "ownerGeneration":owner.generation,"sessionUuid":native}),
                        );
                    }
                    return Ok(json!({"status":"accepted","replayed":true}));
                }
                Receipt::Rejected => return Ok(json!({"status":"rejected","replayed":true})),
                Receipt::Unknown => return Ok(json!({"status":"unknown","replayed":false})),
            }
        }
        let result = if command.generation().is_none() {
            self.open_remote_claude(endpoint, id, &command, owners.as_deref_mut(), None)
                .await
        } else {
            self.continue_remote_claude(
                owners.as_deref_mut().context("远端 Claude 已断开")?,
                &command,
            )
            .await
        };
        if let Some((kind, operation)) = write {
            let outcome = match result {
                Ok(Reply::Accepted {} | Reply::Ready { .. }) => Receipt::Accepted,
                Ok(Reply::Rejected {}) => Receipt::Rejected,
                _ => return Ok(json!({"status":"unknown","replayed":false})),
            };
            if let Err(error) = finish_claude_receipt(
                self.receipts.clone(),
                native,
                operation,
                kind,
                fingerprint,
                outcome,
            )
            .await
            {
                if matches!(result, Ok(Reply::Ready { .. }))
                    && let Some(owner) = owners.as_deref_mut().and_then(Option::take)
                {
                    let _ = owner.channel.close().await;
                }
                return Err(error);
            }
        }
        let mut response = serde_json::to_value(result.context("无法确认所选远端 Claude 状态")?)?;
        response
            .as_object_mut()
            .context("无效的 Claude 响应")?
            .remove("windowsDirectory");
        response["sessionUuid"] = json!(native);
        Ok(response)
    }

    async fn create_remote_claude(
        &self,
        endpoint: Endpoint,
        source: &str,
        command: &Command,
    ) -> Result<Value> {
        let Command::Create {
            operation_id,
            profile_identity,
            session_guard,
            selection,
            ..
        } = command
        else {
            bail!("Claude 新建会话请求无效");
        };
        let operation = *operation_id;
        if let Some(selection) = selection {
            ensure!(
                selection.model_catalog_identity == *profile_identity,
                "Claude 项目或模型已变化"
            );
        }
        let (origin, _) = source.rsplit_once(':').context("Claude 会话标识无效")?;
        let id = format!("{origin}:{operation}");
        ensure!(bridge_transport::claude_session_id(&endpoint.scope, &id)? == operation);
        let slot = self.claude_remote.slot(&id, true).await?;
        let mut owner = slot.lock().await;
        let intent =
            Sha256::digest(serde_json::to_vec(&("claude-remote-create-v1", command))?).into();
        let binding = Sha256::digest(serde_json::to_vec(&(
            &endpoint.scope,
            source,
            profile_identity,
            session_guard,
        ))?)
        .into();
        let receipts = self.receipts.clone();
        let reservation = tokio::task::spawn_blocking(move || {
            receipts.reserve_creation(operation, intent, binding)
        })
        .await??;
        let response = |status: &str, replayed: bool| {
            json!({"id":id,"operationId":operation,
            "sessionUuid":operation,"status":status,"replayed":replayed})
        };
        match reservation {
            CreationReservation::Unknown => return Ok(response("unknown", true)),
            CreationReservation::Created {
                thread_id,
                complete,
            } => {
                ensure!(thread_id == operation, "远端 Claude 创建回执不匹配");
                if !complete {
                    self.receipts
                        .mark_complete(operation, intent, binding, operation)?;
                }
                let mut result = response("created", true);
                if let Some(live) = owner.as_ref()
                    && live.open_operation == operation
                    && live.registration == endpoint.registration
                {
                    self.verify_claude_registration(&live.registration, live.mapped.as_deref())
                        .await?;
                    result["ownerGeneration"] = json!(live.generation);
                }
                return Ok(result);
            }
            CreationReservation::Reserved => (),
        }
        let opened = self
            .open_remote_claude(
                endpoint,
                id.clone(),
                command,
                Some(&mut owner),
                Some(source),
            )
            .await;
        match opened {
            Ok(Reply::Ready { owner_generation }) => {
                let saved = self
                    .receipts
                    .record_created(operation, intent, binding, operation)
                    .and_then(|()| {
                        self.receipts
                            .mark_complete(operation, intent, binding, operation)
                    });
                if saved.is_err() {
                    if let Some(live) = owner.take() {
                        let _ = live.channel.close().await;
                    }
                    return Ok(response("unknown", false));
                }
                let mut result = response("created", false);
                result["ownerGeneration"] = json!(owner_generation);
                Ok(result)
            }
            Ok(Reply::Rejected {}) => {
                self.receipts.release_pending(
                    operation,
                    intent,
                    binding,
                    &bridge_app::DispatchFailure::NotSent(anyhow::anyhow!(
                        "Claude creation rejected before dispatch"
                    )),
                )?;
                Ok(response("rejected", false))
            }
            _ => Ok(response("unknown", false)),
        }
    }

    async fn open_remote_claude(
        &self,
        endpoint: Endpoint,
        id: String,
        command: &Command,
        slot: Option<&mut Option<Owner>>,
        project: Option<&str>,
    ) -> Result<Reply> {
        if slot.as_ref().is_some_and(|owner| owner.is_some()) {
            return Ok(Reply::Rejected {});
        }
        let mut channel = endpoint.remote.claude_channel(endpoint.scope, id).await?;
        let inspect = match project {
            Some(source) => Command::PreviewProject {
                source_id: source.to_owned(),
            },
            None => Command::Preview {},
        };
        let preview: Reply = channel.request(&inspect).await?;
        let Reply::Preview {
            profile_identity,
            session_guard,
            windows_directory,
        } = &preview
        else {
            bail!("无法核验远端 Claude 配置");
        };
        ensure!(valid_claude_guard(profile_identity) && valid_claude_guard(session_guard));
        self.verify_claude_registration(&endpoint.registration, windows_directory.as_deref())
            .await?;
        let Some(slot) = slot else {
            channel.close().await?;
            return Ok(preview);
        };
        let (expected, guard, operation_id) = match command {
            Command::Resume {
                profile_identity,
                session_guard,
                operation_id,
            }
            | Command::Create {
                profile_identity,
                session_guard,
                operation_id,
                ..
            } => (profile_identity, session_guard, operation_id),
            _ => bail!("远端 Claude 启动请求无效"),
        };
        if expected != profile_identity || guard != session_guard {
            channel.close().await?;
            return Ok(Reply::Rejected {});
        }
        let reply: Reply = channel.request(command).await?;
        match reply {
            Reply::Ready { owner_generation } if !owner_generation.is_nil() => {
                self.verify_claude_registration(
                    &endpoint.registration,
                    windows_directory.as_deref(),
                )
                .await?;
                *slot = Some(Owner {
                    registration: endpoint.registration,
                    mapped: windows_directory.clone(),
                    open_operation: *operation_id,
                    generation: owner_generation,
                    channel,
                });
            }
            Reply::Rejected {} => channel.close().await?,
            _ => bail!("远端 Claude 启动结果无效"),
        }
        Ok(reply)
    }

    async fn continue_remote_claude(
        &self,
        slot: &mut Option<Owner>,
        command: &Command,
    ) -> Result<Reply> {
        let mut owner = slot.take().context("远端 Claude 已断开")?;
        let reply: Reply = owner.channel.request(command).await?;
        match (command, &reply) {
            (Command::Close { .. }, Reply::Closed {}) => {
                owner.channel.close().await?;
                return Ok(reply);
            }
            (Command::Status { .. }, Reply::State { .. })
            | (Command::Skills { .. }, Reply::Skills { .. })
            | (Command::Models { .. }, Reply::Models { .. })
            | (Command::Approvals { .. }, Reply::Approvals { .. })
            | (
                Command::Send { .. }
                | Command::Compact { .. }
                | Command::Settings { .. }
                | Command::Stop { .. }
                | Command::Respond { .. }
                | Command::Rename { .. },
                Reply::Accepted {} | Reply::Rejected {},
            ) => (),
            _ => bail!("远端 Claude 响应与操作不符"),
        }
        self.verify_claude_registration(&owner.registration, owner.mapped.as_deref())
            .await?;
        *slot = Some(owner);
        Ok(reply)
    }
}
