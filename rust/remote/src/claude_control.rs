//! One explicitly opened native process per stdin. No Codex journal, daemon or shell.
use crate::{claude_history::Profile, wsl_profile::native_executable};
use anyhow::{Context, Result, ensure};
use bridge_app::normalization::validate_claude_creation_model;
use bridge_claude::{
    ClaudeCliRuntime, ClaudeCliStore, ClaudeLaunchModel, ClaudeRuntimeStatus,
    control::{Command, Reply},
};
use std::{collections::HashSet, env};
use uuid::Uuid;

struct Preview {
    scope: [u8; 32],
    guard: String,
    project_source: Option<String>,
}

struct Owner {
    profile: Profile,
    preview: Option<Preview>,
    runtime: Option<ClaudeCliRuntime>,
    operations: HashSet<Uuid>,
}

impl Owner {
    async fn execute(&mut self, target: &str, id: &str, command: Command) -> Result<Reply> {
        command.validate()?;
        let (store, origin) = self.profile.store(target)?;
        let session = store.session_uuid(id).context("Claude session changed")?;
        let project_source = match &command {
            Command::PreviewProject { source_id } => Some(source_id.as_str()),
            Command::Create { operation_id, .. } => {
                ensure!(*operation_id == session);
                Some(
                    self.preview
                        .as_ref()
                        .and_then(|p| p.project_source.as_deref())
                        .context("missing project review")?,
                )
            }
            _ => None,
        };
        if let Some(source) = project_source {
            ensure!(source != id && store.session_uuid(source).is_some());
        }
        let snapshot = store.control_snapshot(project_source.unwrap_or(id))?;
        let node = env::split_paths(&env::var_os("PATH").unwrap_or_default())
            .filter(|path| path.is_absolute())
            .map(|path| path.join("node"))
            .find(|path| path.is_file());
        ensure!(native_executable(snapshot.executable(), node.as_deref()));
        let scope = snapshot.scope;
        let profile_identity = scope
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        if matches!(
            command,
            Command::Preview {} | Command::PreviewProject { .. }
        ) {
            ensure!(self.preview.is_none());
            if project_source.is_some() {
                snapshot.creation_project()?;
            }
            let windows_directory = self.profile.mapping().await?;
            ensure!(self.profile.store(target)?.1 == origin);
            let session_guard = snapshot.guard().to_owned();
            self.preview = Some(Preview {
                scope,
                guard: session_guard.clone(),
                project_source: project_source.map(str::to_owned),
            });
            return Ok(Reply::Preview {
                profile_identity,
                session_guard,
                windows_directory,
            });
        }
        let preview = self.preview.as_ref().context("missing Claude preview")?;
        ensure!(
            preview.scope == scope && preview.project_source.as_deref() == project_source,
            "Claude identity changed"
        );
        if let Some((_, operation)) = command.write() {
            ensure!(self.operations.len() < 4096 && self.operations.insert(operation));
        }
        if let Command::Resume {
            profile_identity: requested,
            session_guard,
            ..
        }
        | Command::Create {
            profile_identity: requested,
            session_guard,
            ..
        } = &command
        {
            ensure!(self.runtime.is_none() && self.operations.len() == 1);
            if requested != &profile_identity
                || session_guard != &preview.guard
                || session_guard != snapshot.guard()
            {
                return Ok(Reply::Rejected {});
            }
        }
        if let Command::Create {
            text, selection, ..
        } = &command
        {
            let source = project_source.context("missing source")?;
            let (cwd, project) = snapshot.creation_project()?;
            // The native CLI runs on this machine. All channel IDs and subsequent
            // controls still use the original, target-bound remote profile.
            let local = ClaudeCliStore::new(store.profile_dir(), "local");
            let creation = local.prepare_create_target(session, cwd)?;
            ensure!(
                creation.model_scope()? == project && creation.executable == snapshot.executable()
            );
            let model = selection
                .clone()
                .map(|s| ClaudeLaunchModel::from_selection(s, project));
            let Ok(runtime) = local.launch_verified_creation(&creation, model).await else {
                return Ok(Reply::Rejected {});
            };
            let owner_generation = runtime.owner_generation();
            self.runtime = Some(runtime);
            let runtime = self.runtime.as_mut().context("missing Claude owner")?;
            if let Some(selection) = selection {
                let catalog = runtime.creation_catalog(&project).cloned();
                if validate_claude_creation_model(selection, profile_identity, catalog).is_err() {
                    return Ok(Reply::Rejected {});
                }
            }
            let current = store.control_snapshot(source)?;
            ensure!(
                self.profile.store(target)?.1 == origin
                    && current.scope == scope
                    && current.guard() == snapshot.guard()
                    && runtime.session_id() == session
            );
            let message = Uuid::new_v4();
            runtime
                .send_text_with_message_uuid(owner_generation, session, Some(message), text)
                .await?;
            let detail = local
                .wait_for_created_message(&creation, message)
                .await
                .context("unconfirmed Claude creation")?;
            ensure!(
                detail.session.permission_mode == runtime.permission_mode()
                    && self.profile.store(target)?.1 == origin
            );
            let created = store.control_snapshot(id)?;
            ensure!(created.creation_project()?.1 == project);
            self.preview = Some(Preview {
                scope: created.scope,
                guard: created.guard().to_owned(),
                project_source: None,
            });
            return Ok(Reply::Ready { owner_generation });
        }
        if let Command::Resume { .. } = command {
            let Ok(verified) = snapshot.verify(&store) else {
                return Ok(Reply::Rejected {});
            };
            ensure!(
                self.profile.store(target)?.1 == origin && verified.session.native_id == session
            );
            let runtime = ClaudeCliRuntime::launch(verified).await?;
            let owner_generation = runtime.owner_generation();
            self.runtime = Some(runtime);
            ensure!(
                self.profile.store(target)?.1 == origin
                    && store.control_snapshot(id)?.scope == scope
            );
            return Ok(Reply::Ready { owner_generation });
        }
        let runtime = self.runtime.as_mut().context("missing Claude owner")?;
        let owner = runtime.owner_generation();
        ensure!(command.generation() == Some(owner) && runtime.session_id() == session);
        let reply = match command {
            Command::Status { .. } => runtime.control_state(&snapshot)?,
            Command::Skills { .. } => Reply::Skills {
                skills: runtime.session_skills(&snapshot).await?,
            },
            Command::Compact {
                operation_id,
                session_guard,
                ..
            } => {
                if session_guard != snapshot.guard()
                    || !runtime.compact_session(&snapshot, operation_id).await?
                {
                    return Ok(Reply::Rejected {});
                }
                Reply::Accepted {}
            }
            Command::Rename {
                operation_id,
                session_guard,
                title,
                ..
            } => {
                if session_guard != snapshot.guard()
                    || !runtime
                        .rename_session(&store, &snapshot, operation_id, &title)
                        .await?
                {
                    return Ok(Reply::Rejected {});
                }
                Reply::Accepted {}
            }
            Command::Models { operation_id, .. } => {
                let source = runtime.session_models(operation_id).await?;
                let current = store.control_snapshot(id)?;
                ensure!(current.scope == scope && current.guard() == snapshot.guard());
                Reply::Models {
                    model_catalog_identity: source.identity(
                        session,
                        &profile_identity,
                        current.guard(),
                    )?,
                    catalog: source.catalog,
                    current_model: source.applied.model,
                    current_effort: source.applied.effort,
                }
            }
            Command::Settings {
                operation_id,
                selection,
                ..
            } => {
                if runtime.status() != ClaudeRuntimeStatus::Idle {
                    return Ok(Reply::Rejected {});
                }
                let Ok(source) = runtime.session_models(Uuid::new_v4()).await else {
                    return Ok(Reply::Rejected {});
                };
                let current = store.control_snapshot(id)?;
                let identity = source.identity(session, &profile_identity, current.guard())?;
                if current.scope != scope
                    || current.guard() != snapshot.guard()
                    || self.profile.store(target)?.1 != origin
                    || validate_claude_creation_model(
                        &selection,
                        identity,
                        Some(source.catalog.clone()),
                    )
                    .is_err()
                {
                    return Ok(Reply::Rejected {});
                }
                // From the first native write, any unconfirmed result retires the
                // channel and leaves the desktop receipt unknown.
                runtime
                    .change_model(operation_id, &source, &selection)
                    .await?;
                ensure!(store.control_snapshot(id)?.scope == scope);
                Reply::Accepted {}
            }
            Command::Approvals { .. } => Reply::Approvals {
                requests: runtime.approvals(owner).await?,
            },
            Command::Send {
                operation_id,
                text,
                plugins,
                ..
            } => {
                if runtime.status() != ClaudeRuntimeStatus::Idle {
                    return Ok(Reply::Rejected {});
                }
                if runtime
                    .send_message(owner, operation_id, text, plugins)
                    .await?
                {
                    Reply::Accepted {}
                } else {
                    Reply::Rejected {}
                }
            }
            Command::Stop { operation_id, .. } => {
                if !matches!(
                    runtime.status(),
                    ClaudeRuntimeStatus::Running | ClaudeRuntimeStatus::ApprovalRequired
                ) {
                    return Ok(Reply::Rejected {});
                }
                runtime.interrupt(owner, operation_id).await?;
                Reply::Accepted {}
            }
            Command::Respond {
                operation_id,
                response,
                ..
            } => {
                if runtime.respond(owner, operation_id, response).await? {
                    Reply::Accepted {}
                } else {
                    Reply::Rejected {}
                }
            }
            Command::Close { .. } => {
                runtime.close().await?;
                self.runtime = None;
                Reply::Closed {}
            }
            Command::Preview {}
            | Command::PreviewProject { .. }
            | Command::Create { .. }
            | Command::Resume { .. } => unreachable!(),
        };
        ensure!(self.profile.store(target)?.1 == origin);
        Ok(reply)
    }
}

pub async fn serve() -> Result<()> {
    let mut owner = Owner {
        profile: Profile::selected()?,
        preview: None,
        runtime: None,
        operations: HashSet::new(),
    };
    let result = bridge_transport::serve_claude_control(
        tokio::io::stdin(),
        tokio::io::stdout(),
        async |target, id, command| owner.execute(&target, &id, command).await,
    )
    .await;
    if let Some(mut runtime) = owner.runtime.take() {
        runtime.close().await?;
    }
    result
}
