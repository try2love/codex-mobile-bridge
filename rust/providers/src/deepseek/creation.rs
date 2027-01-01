//! New conversations use a registered native workspace. The gateway request
//! id never becomes a reusable Harness session id.
use super::{
    CHANGED, INVALID, Selection, Verified,
    connection::Reader,
    control::{digest, valid_title, validate_selection},
};
use anyhow::{Context, Result, ensure};
use bridge_platform::verified_path::directory_identity;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{collections::HashSet, path::Path};
use uuid::Uuid;

#[derive(Deserialize)]
pub(super) struct Projects {
    projects: Vec<Project>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Project {
    workspace_id: Option<String>,
    cwd: String,
    name: String,
}

struct Workspace {
    id: String,
    name: String,
    cwd: String,
    directory: String,
    key: String,
}

impl Workspace {
    fn check(&self) -> Result<()> {
        let current = directory_identity(Path::new(&self.cwd))?;
        ensure!(
            current.canonical_path == self.cwd && current.object_id == self.directory,
            CHANGED
        );
        Ok(())
    }
}

pub struct Creation {
    plugin: Verified,
    project: Workspace,
    account: Value,
    models: Vec<Value>,
    revision: String,
}

pub struct PreparedCreation<'a> {
    target: &'a Creation,
    reader: Reader<'a>,
    existing: HashSet<String>,
    selection: Selection,
    title: Option<String>,
    body: Value,
}

fn capabilities() -> Value {
    json!({"models":true,"manualModels":true,"effort":true,"manualEffort":true})
}

impl Verified {
    fn registered(&self, scope: [u8; 32], list: Projects) -> Result<Vec<Workspace>> {
        ensure!(list.projects.len() <= 10000, INVALID);
        let mut workspaces = Vec::new();
        let mut ids = HashSet::new();
        for project in list.projects {
            // The projects response also contains historical cwd hints, including
            // child agents. Only registry members carry a workspaceId.
            let Some(id) = project.workspace_id else {
                continue;
            };
            let path = Path::new(&project.cwd);
            ensure!(
                !id.is_empty() && id.len() <= 512 && ids.insert(id.clone()),
                INVALID
            );
            if !path.is_absolute()
                || path.parent().is_none()
                || project.cwd.chars().any(char::is_control)
            {
                continue;
            }
            let Ok(directory) = directory_identity(path) else {
                continue;
            };
            if directory.canonical_path != project.cwd {
                continue;
            }
            let key = hex::encode(digest((
                "harness-workspace",
                scope,
                self.pinned.instance_id,
                self.generation(),
                &id,
                &project.cwd,
                &directory.object_id,
            ))?);
            workspaces.push(Workspace {
                id,
                name: project.name,
                cwd: project.cwd,
                directory: directory.object_id,
                key,
            });
        }
        Ok(workspaces)
    }

    pub async fn creation_projects(&self, scope: [u8; 32]) -> Result<Vec<Value>> {
        let projects = self.connect().await?.projects().await?;
        Ok(self
            .registered(scope, projects)?
            .into_iter()
            .map(|row| {
                json!({"key":row.key,"name":row.name,"cwd":row.cwd,"environment":"desktop",
                "surface":"desktop","host":"local"})
            })
            .collect())
    }

    pub async fn creation(self, scope: [u8; 32], key: &str) -> Result<Creation> {
        // Both reads share the same verified endpoint and the gateway's read
        // deadline. Reader rechecks the registration around each request.
        let reader = self.connect().await?;
        let projects = reader.projects().await?;
        let project = self
            .registered(scope, projects)?
            .into_iter()
            .find(|row| row.key == key)
            .context(CHANGED)?;
        let (account, models) = reader.active_models(None).await?;
        let revision = hex::encode(digest((
            &project.key,
            &account["modelCatalogIdentity"],
            &models,
        ))?);
        project.check()?;
        Ok(Creation {
            plugin: self,
            project,
            account,
            models,
            revision,
        })
    }
}

impl Creation {
    pub fn catalog(&self) -> Value {
        json!({"models":self.models,"currentModel":self.account["currentModel"],
            "currentEffort":self.account["currentEffort"],"capabilities":capabilities(),
            "cache":{"identity":self.revision}})
    }

    pub fn binding(&self) -> Result<[u8; 32]> {
        digest((
            "harness-create",
            &self.project.key,
            &self.account["modelCatalogIdentity"],
        ))
    }

    pub async fn prepare(
        &self,
        selection: Selection,
        title: Option<String>,
    ) -> Result<PreparedCreation<'_>> {
        ensure!(
            selection.model_catalog_identity == self.revision
                && title.as_deref().is_none_or(valid_title),
            CHANGED
        );
        validate_selection(
            &selection,
            self.account["activeId"].as_str().context(CHANGED)?,
            &self.models,
            &capabilities(),
        )?;
        let reader = self.plugin.connect().await?;
        let existing = reader
            .sessions()
            .await?
            .into_iter()
            .map(|row| row.id)
            .collect();
        let (account, models) = reader.active_models(None).await?;
        ensure!(
            self.account["modelCatalogIdentity"] == account["modelCatalogIdentity"]
                && self.models == models,
            CHANGED
        );
        let mut body = serde_json::to_value(&selection)?;
        body.as_object_mut()
            .context(INVALID)?
            .remove("modelCatalogIdentity");
        body["workspace"] =
            json!({"id":self.project.id,"cwd":self.project.cwd,"directory":self.project.directory});
        if let Some(title) = &title {
            body["title"] = json!(title);
        }
        self.project.check()?;
        Ok(PreparedCreation {
            target: self,
            reader,
            existing,
            selection,
            title,
            body,
        })
    }
}

impl PreparedCreation<'_> {
    pub async fn dispatch(self, authorized: impl Fn() -> bool) -> Result<Uuid> {
        let Self {
            target,
            reader,
            existing,
            selection,
            title,
            body,
        } = self;
        ensure!(authorized(), CHANGED);
        let id = reader.create(body).await?;
        ensure!(authorized() && !existing.contains(&id), CHANGED);
        let row = reader
            .sessions()
            .await?
            .into_iter()
            .find(|s| s.id == id)
            .context(CHANGED)?;
        ensure!(
            row.project_id.as_ref() == Some(&target.project.id)
                && row.cwd == target.project.cwd
                && row.project()?.1 == target.project.directory
                && row.model.as_ref() == Some(&selection.model)
                && selection
                    .effort
                    .is_none_or(|effort| row.effort.as_ref() == Some(&effort))
                && title.is_none_or(|title| row.title == title),
            CHANGED
        );
        let (after, _) = reader.active_models(Some(&id)).await?;
        ensure!(
            authorized() && after["modelCatalogIdentity"] == target.account["modelCatalogIdentity"],
            CHANGED
        );
        Ok(row.public_uuid(target.plugin.pinned.instance_id))
    }
}
