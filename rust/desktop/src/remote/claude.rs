use super::{
    REMOTE_HISTORY_TIMEOUT, Remote, RemoteAccess, canonical_codex_home, resolve_host,
    validate_host_id,
};
use crate::client_profiles::ClientProfiles;
use anyhow::{Context, Result, ensure};
use bridge_domain::claude::ClaudeSession;
use bridge_transport::{ClaudePage, ClaudeRead, ClaudeSnapshot};
use serde::Deserialize;
use serde_json::{Value, json};
#[cfg(windows)]
use sha2::{Digest, Sha256};
use std::path::PathBuf;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ClaudeTarget {
    pub transport: Transport,
    pub host_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Transport {
    Ssh,
    Wsl,
}

impl ClaudeTarget {
    pub fn response(&self, page: ClaudePage) -> Result<Value> {
        let runtime = match self.transport {
            Transport::Ssh => "ssh",
            Transport::Wsl => "wsl",
        };
        // Both fields are local registration facts, never supplied by the remote CLI.
        let project = |mut row: ClaudeSession| -> Result<Value> {
            row.host.clone_from(&self.host_id);
            row.access.runtime = Some(runtime.into());
            let mut value = serde_json::to_value(row)?;
            value["runtime"] = json!(runtime);
            Ok(value)
        };
        Ok(match page {
            ClaudePage::List(list) => {
                let sessions = list
                    .sessions
                    .into_iter()
                    .map(project)
                    .collect::<Result<Vec<_>>>()?;
                json!({"hostId":self.host_id,"connected":list.connected,"readOnly":true,
                    "sessions":sessions,"complete":list.complete,"hasMore":list.has_more})
            }
            ClaudePage::History {
                session,
                messages,
                turns,
                history,
            } => {
                let row = project(*session)?;
                json!({"hostId":self.host_id,"connected":true,"readOnly":true,
                    "session":row,"capabilities":row["capabilities"],"messages":messages,
                    "turns":turns,"history":history,"notice":""})
            }
            ClaudePage::Sync(_) | ClaudePage::Changed => {
                anyhow::bail!("无效的 Claude 桌面历史响应")
            }
        })
    }
}

#[derive(PartialEq)]
pub(crate) enum Registration {
    Ssh(PathBuf, bridge_codex::ManagedSshHost),
    #[cfg(windows)]
    Wsl(bridge_storage::WslProfile),
}

pub(crate) struct Endpoint {
    pub remote: Remote,
    pub scope: String,
    pub registration: Registration,
}

impl Registration {
    pub async fn check(&self, profiles: ClientProfiles, mapped: Option<&str>) -> Result<()> {
        #[cfg(not(windows))]
        let _ = profiles;
        match self {
            Self::Ssh(home, host) => ensure!(
                mapped.is_none() && resolve_host(home, &host.host_id).await? == *host,
                "受管 SSH 主机登记已变化"
            ),
            #[cfg(windows)]
            Self::Wsl(profile) => {
                let mapped = mapped.context("WSL 目录映射缺失")?.to_owned();
                let profile = profile.clone();
                super::ensure_wsl_distribution_running(&profile.distribution).await?;
                tokio::task::spawn_blocking(move || {
                    ensure!(
                        profiles
                            .directory
                            .wsl_profiles(bridge_domain::WslProvider::Claude)?
                            .contains(&profile),
                        "WSL Claude 入口已变化"
                    );
                    profiles.check_wsl_mapping(&profile.distribution, &mapped)
                })
                .await??;
            }
        }
        Ok(())
    }
}

impl RemoteAccess {
    pub(crate) async fn claude_endpoint(
        &self,
        target: &ClaudeTarget,
        home: Option<PathBuf>,
        profiles: ClientProfiles,
    ) -> Result<Endpoint> {
        let id = &target.host_id;
        #[cfg(not(windows))]
        let _ = profiles;
        match target.transport {
            Transport::Ssh => {
                validate_host_id(id)?;
                let home = canonical_codex_home(&home.context("缺少受管 SSH 配置")?)?;
                let host = resolve_host(&home, id).await?;
                let scope = bridge_providers::claude_ssh_scope(&home, id, &host.alias)?;
                Ok(Endpoint {
                    remote: Remote::ssh(&host.alias, self.helper()?)?,
                    scope,
                    registration: Registration::Ssh(home, host),
                })
            }
            #[cfg(windows)]
            Transport::Wsl => {
                let entries = tokio::task::spawn_blocking(move || {
                    profiles
                        .directory
                        .wsl_profiles(bridge_domain::WslProvider::Claude)
                })
                .await??;
                let profile = entries
                    .into_iter()
                    .find(|entry| entry.enabled && entry.id == *id)
                    .context("找不到已启用的 WSL Claude 入口")?;
                let helper = self.helper()?;
                let remote = Remote::wsl(
                    &profile.distribution,
                    &profile.user,
                    &profile.config_dir,
                    helper.executable(),
                    helper.version(),
                    helper.digest(),
                )?;
                let binding = serde_json::to_vec(&(
                    "claude-wsl",
                    id,
                    &profile.distribution,
                    &profile.user,
                    &profile.config_dir,
                ))?;
                super::ensure_wsl_distribution_running(&profile.distribution).await?;
                Ok(Endpoint {
                    remote,
                    scope: format!("{:x}", Sha256::digest(binding)),
                    registration: Registration::Wsl(profile),
                })
            }
            #[cfg(not(windows))]
            Transport::Wsl => anyhow::bail!("WSL Claude 仅支持 Windows"),
        }
    }

    pub(crate) async fn claude_read(
        &self,
        endpoint: &Endpoint,
        query: ClaudeRead,
    ) -> Result<ClaudeSnapshot> {
        tokio::time::timeout(
            REMOTE_HISTORY_TIMEOUT,
            endpoint.remote.claude_read(endpoint.scope.clone(), query),
        )
        .await
        .context("读取远端 Claude 历史超时")?
        .map_err(|_| anyhow::anyhow!("无法核验目标或 Claude 历史，请重新读取会话列表"))
    }

    pub(crate) fn claude_slot(
        &self,
        target: &ClaudeTarget,
        write: bool,
    ) -> Result<tokio::sync::OwnedSemaphorePermit> {
        if !write {
            return self.acquire_read_slot();
        }
        let slots = match target.transport {
            Transport::Ssh => &self.ssh_write_slots,
            Transport::Wsl => &self.wsl_write_slots,
        };
        slots
            .clone()
            .try_acquire_owned()
            .context("远端写入任务繁忙")
    }
}
