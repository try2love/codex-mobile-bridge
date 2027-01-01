//! Native workspace membership is part of the Harness control owner. Hold
//! selection through read-back and retire the old bindings before dispatch.
use super::{ControlState, Shared, Verified, changed, disabled, plugin_read, revision, unknown};
use axum::{
    Json,
    response::{IntoResponse, Response},
};
use bridge_app::{
    OrganizationChoice, OrganizationCommandInput, OrganizationNotSent, OrganizationSnapshot,
    ThreadExecutionIdentity,
};
use bridge_providers::deepseek::WorkspaceMembership;
use serde_json::{Value, json};
use std::time::Instant;
use uuid::Uuid;

struct Selection {
    plugin: Verified,
    state: ControlState,
    binding: Uuid,
    version: String,
    snapshot: OrganizationSnapshot,
}

fn snapshot(id: &str, membership: WorkspaceMembership) -> OrganizationSnapshot {
    OrganizationSnapshot {
        id: id.to_owned(),
        identity: ThreadExecutionIdentity {
            id: id.to_owned(),
            cwd: None,
            // The journal needs a stable owner comparison, not the private path or account.
            model_provider: Some(hex::encode(membership.owner)),
        },
        project_id: membership.project_id,
        projects: membership
            .choices
            .into_iter()
            .map(|(id, name)| OrganizationChoice { id, name })
            .collect(),
        section_id: None,
        sections: vec![],
        status: "confirmed".into(),
    }
}

async fn selected(
    service: &Shared,
    login: &str,
    generation: Uuid,
    id: &str,
) -> Result<Option<Selection>, Response> {
    let controls = &service.deepseek_controls;
    let Some(binding) = controls
        .attached(login, generation, id)
        .filter(|_| service.local_management)
    else {
        return Ok(None);
    };
    let started = Instant::now();
    let session = id.to_owned();
    let (plugin, state, membership) = service
        .deepseek
        .read_waiting(generation, move |plugin| {
            plugin_read(async {
                let state = plugin.observe_control(&session).await?;
                let choices = if state.can_organize() {
                    Some(state.projects(&plugin).await?)
                } else {
                    None
                };
                Ok((plugin, state, choices))
            })
            .map_err(|_| super::super::Failure::Unavailable)
        })
        .await
        .map_err(|_| changed())?;
    if !service.auth.active_owner(login)
        || !service.deepseek.active(generation)
        || controls.binding(login, generation, id, &state, started) != Some(binding)
    {
        return Err(changed());
    }
    Ok(membership.map(|membership| Selection {
        version: revision(login, generation, Some(binding), &state),
        snapshot: snapshot(id, membership),
        state,
        binding,
        plugin,
    }))
}

pub(in crate::api) async fn panel(
    service: &Shared,
    login: &str,
    generation: Uuid,
    id: &str,
    panel: &mut Value,
) -> Result<(), Response> {
    let _selection = service.deepseek_controls.selection.read().await;
    panel["scope"] = json!("native");
    panel["projectScope"] = json!("native");
    panel["projects"] = json!([]);
    panel["projectId"] = Value::Null;
    let Some(current) = selected(service, login, generation, id).await? else {
        panel["projectReadOnly"] = json!(true);
        return Ok(());
    };
    panel["projectRevision"] = json!(current.version);
    panel["projectId"] = json!(current.snapshot.project_id);
    panel["projects"] = current
        .snapshot
        .projects
        .iter()
        .filter(|choice| {
            current
                .snapshot
                .project_id
                .as_ref()
                .is_none_or(|id| id == &choice.id)
        })
        .map(|choice| json!({"id":choice.id, "title":choice.name}))
        .collect();
    Ok(())
}

pub(in crate::api) async fn change(
    service: Shared,
    login: String,
    generation: Uuid,
    id: String,
    version: String,
    command: OrganizationCommandInput,
) -> Result<Response, Response> {
    let controls = &service.deepseek_controls;
    let _dispatch = controls.dispatch.try_lock().map_err(|_| changed())?;
    let _selection = controls.selection.write().await;
    let current = selected(&service, &login, generation, &id)
        .await?
        .ok_or_else(disabled)?;
    if current.version != version
        || current.snapshot.project_id != command.mutation.expected_id
        || (current.snapshot.project_id.is_some() && command.mutation.target_id.is_some())
    {
        return Err(changed());
    }
    let expected = command.mutation.target_id.clone();
    let job = service.clone();
    let owner = login.clone();
    let result = tokio::task::spawn_blocking(move || {
        let mut sent = false;
        let result = job.native_projects.perform(
            &id,
            &command,
            || Ok(current.snapshot.clone()),
            |mutation| {
                let authorized = || {
                    if !job.auth.active_owner(&owner)
                        || !job.deepseek.active(generation)
                        || job.deepseek_controls.attached(&owner, generation, &id)
                            != Some(current.binding)
                    {
                        return false;
                    }
                    job.deepseek_controls.detach_session(generation, &id);
                    sent = true;
                    true
                };
                let after = tokio::runtime::Handle::current()
                    .block_on(current.state.set_project(
                        &current.plugin,
                        mutation.target_id.as_deref(),
                        authorized,
                    ))?
                    .ok_or_else(|| OrganizationNotSent("Harness 项目已变化".into()))?;
                Ok(snapshot(&id, after))
            },
        );
        (sent, result)
    })
    .await
    .map_err(|_| unknown())?;
    if result.0 {
        service
            .updates
            .list_changed(crate::api::pins::Provider::Deepseek);
    }
    match result {
        (_, Ok(after))
            if after.project_id == expected
                && service.auth.active_owner(&login)
                && service.deepseek.active(generation) =>
        {
            Ok(
                Json(json!({"status":"confirmed","scope":"native","projectId":expected}))
                    .into_response(),
            )
        }
        (_, Err(error)) if error.is::<OrganizationNotSent>() => Err(changed()),
        (false, _) => Err(changed()),
        _ => Ok(unknown()),
    }
}
