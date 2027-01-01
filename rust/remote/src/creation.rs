use crate::{HelperWriter, write_receipts::CreationReservation};
use anyhow::{Context, Result, bail, ensure};
use bridge_codex::{
    LocalRuntime,
    app_server_stdio::StdioRequestError,
    catalog::creation::{self, Choice, CreationCatalog},
    creation::{CliDirectory, CreationSession, EmptyThread, OwnerSession},
};
use bridge_domain::Source;
use bridge_transport::{CliProject, CreationQuery, CreationReply, RemoteCreator};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::path::Path;
use uuid::Uuid;

#[async_trait::async_trait]
impl RemoteCreator for HelperWriter {
    async fn creation(&self, target: [u8; 32], operation: CreationQuery) -> Result<CreationReply> {
        operation.validate()?;
        let projects =
            CliDirectory::discover(&self.codex, &self.home, target, &self.cursor_key).await?;
        let key = match &operation {
            CreationQuery::Projects {} => {
                return Ok(CreationReply::Projects {
                    projects: projects
                        .into_iter()
                        .map(|row| CliProject {
                            key: row.key,
                            name: row.name,
                        })
                        .collect(),
                });
            }
            CreationQuery::Models { project } | CreationQuery::Create { project, .. } => project,
        };
        let project = projects
            .into_iter()
            .find(|entry| entry.key == *key)
            .context("project has changed")?;
        let runtime = LocalRuntime::discover(&self.home)?;
        ensure!(runtime.home() == self.home);
        let connection = runtime.connect_cli_creator().await?;
        let mut owner = OwnerSession {
            runtime,
            connection,
        };
        let reply = match operation {
            CreationQuery::Models { .. } => {
                self.catalog(&owner, &project)
                    .await
                    .map(|current| CreationReply::Models {
                        catalog: current.catalog,
                        identity: current.identity,
                    })
            }
            CreationQuery::Create {
                request,
                title,
                selection,
                ..
            } => {
                self.create(
                    &mut owner,
                    &project,
                    target,
                    request,
                    title.trim(),
                    Choice::Selected(selection),
                )
                .await
            }
            CreationQuery::Projects {} => unreachable!(),
        };
        owner.connection.client.close().await;
        reply
    }
}

impl HelperWriter {
    async fn catalog(
        &self,
        owner: &OwnerSession,
        project: &CliDirectory,
    ) -> Result<CreationCatalog> {
        project.verify()?;
        let catalog = creation::read_with_key(
            &owner.runtime,
            &owner.connection,
            &project.key,
            Some(Path::new(&project.cwd)),
            &self.cursor_key,
        )
        .await?;
        project.verify()?;
        Ok(catalog)
    }

    async fn create(
        &self,
        owner: &mut OwnerSession,
        project: &CliDirectory,
        target: [u8; 32],
        request: Uuid,
        title: &str,
        choice: Choice,
    ) -> Result<CreationReply> {
        let runtime = owner
            .connection
            .owner
            .as_ref()
            .context("unverified runtime")?;
        runtime.validate()?;
        let cwd = Path::new(&project.cwd);
        let intent = serde_json::to_vec(&(
            "remote-cli-create-v1",
            target,
            runtime,
            cwd,
            &project.object_id,
            title,
        ))?;
        let binding = choice.bind_intent(Sha256::digest(intent).into());
        let receipt = self.receipts.reserve_creation(request, &binding)?;
        let (thread, provider) = match receipt {
            CreationReservation::Recorded {
                thread,
                complete: true,
            } => {
                return Ok(CreationReply::Created {
                    request,
                    thread,
                    replayed: true,
                });
            }
            CreationReservation::Recorded {
                thread,
                complete: false,
            } => (thread, None),
            CreationReservation::Reserved => {
                let selection = choice.selection().context("missing model selection")?;
                let mut params = json!({"threadSource":"cli","cwd":cwd,"ephemeral":false,"historyMode":"paginated"});
                let prepared = async {
                    let current = self.catalog(owner, project).await?;
                    current.apply(selection, &mut params)?;
                    project.verify()?;
                    Ok::<_, anyhow::Error>(current.provider)
                }
                .await;
                let provider = match prepared {
                    Ok(provider) => provider,
                    Err(error) => {
                        self.receipts.release_unsent_creation(request, &binding)?;
                        return Err(error);
                    }
                };
                let response = match owner.request("thread/start", params).await {
                    Ok(response) => response,
                    Err(StdioRequestError::NotSent(_)) => {
                        self.receipts.release_unsent_creation(request, &binding)?;
                        bail!("thread/start not sent")
                    }
                    Err(StdioRequestError::Unknown(_)) => bail!("thread/start outcome unknown"),
                };
                creation::verify_start(selection, &response, &provider, cwd)?;
                let thread = Uuid::parse_str(
                    response["thread"]["id"]
                        .as_str()
                        .context("missing thread")?,
                )?;
                ensure!(response["thread"]["projectId"].is_null());
                self.receipts.record_created(request, &binding, thread)?;
                (thread, Some(provider))
            }
        };
        let replayed = provider.is_none();
        let empty = EmptyThread {
            id: thread,
            cwd,
            title,
            project: None,
            directory_identity: Some(&project.object_id),
        };
        let saved = empty.finish(owner, !replayed).await?;
        ensure!(provider.is_none_or(|selected| selected == saved));
        empty.verify_index(&self.home, Source::Cli, &saved).await?;
        self.receipts.complete_creation(request, &binding, thread)?;
        Ok(CreationReply::Created {
            request,
            thread,
            replayed,
        })
    }
}
