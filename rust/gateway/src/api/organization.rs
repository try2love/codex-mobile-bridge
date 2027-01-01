//! The shared session menu edits Bridge labels except for verified native
//! Harness workspaces. The browser never chooses a profile, directory or host.
use super::{
    Gateway, Shared, claude_ssh, deepseek, error,
    pins::{self, Provider},
    valid_organization_id,
};
use axum::{
    Json,
    extract::{Path, Query, RawQuery, State, rejection::JsonRejection},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use bridge_app::{
    DisplayChange, DisplayChangeKind, DisplayGroupItem, DisplaySnapshot, OrganizationCommandInput,
    OrganizationKind, OrganizationMutation,
};
use bridge_domain::claude::{ClaudePage, ClaudeRead};
use serde::{Deserialize, Deserializer};
use serde_json::{Value, json};
use uuid::Uuid;

pub(super) fn group(environment: &str, row: &Value) -> String {
    json!([
        environment,
        row["host"].as_str().unwrap_or("local"),
        row["backend"]
    ])
    .to_string()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Selection {
    session_id: String,
}

// Explicit null removes an assignment. A missing target must never remove it.
fn provided<'de, D: Deserializer<'de>>(input: D) -> Result<Option<Option<String>>, D::Error> {
    Option::<String>::deserialize(input).map(Some)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Request {
    id: Uuid,
    session_id: String,
    expected_state: String,
    kind: String,
    title: Option<String>,
    #[serde(default, deserialize_with = "provided")]
    target_id: Option<Option<String>>,
    #[serde(default, deserialize_with = "provided")]
    expected_id: Option<Option<String>>,
}

impl Request {
    fn action(&self) -> Option<DisplayChangeKind> {
        if self.id.is_nil() || self.expected_state.len() != 64 {
            return None;
        }
        if let Some(title) = &self.title {
            if self.target_id.is_some()
                || self.expected_id.is_some()
                || title.chars().any(char::is_control)
                || !(1..=120).contains(&title.trim().chars().count())
            {
                return None;
            }
            let title = title.trim().to_owned();
            return match self.kind.as_str() {
                "create-project" => Some(DisplayChangeKind::CreateProject { title }),
                "create-section" => Some(DisplayChangeKind::CreateSection { title }),
                _ => None,
            };
        }
        let target_id = self.target_id.clone()?;
        let expected_id = self.expected_id.clone()?;
        if !valid_organization_id(target_id.as_deref())
            || !valid_organization_id(expected_id.as_deref())
        {
            return None;
        }
        Some(DisplayChangeKind::Assign {
            kind: OrganizationKind::parse(&self.kind)?,
            target_id,
            expected_id,
        })
    }
}

fn invalid() -> Response {
    error(StatusCode::BAD_REQUEST, "会话分类设置无效")
}

fn changed() -> Response {
    error(StatusCode::CONFLICT, "会话或分类已变化，请重新打开菜单")
}

fn unavailable() -> Response {
    error(StatusCode::SERVICE_UNAVAILABLE, "无法读写会话分类")
}

struct Target {
    provider: Provider,
    group: String,
    id: String,
    revision: String,
    generation: Option<Uuid>,
    native_project: bool,
}

impl Target {
    fn active(&self, service: &Gateway, login: &str) -> bool {
        service.auth.active_owner(login)
            && match self.provider {
                Provider::Claude => true,
                Provider::Zcode => self.generation.is_some_and(|id| service.zcode.active(id)),
                Provider::Antigravity => self
                    .generation
                    .is_some_and(|id| service.antigravity.active(id)),
                Provider::Deepseek => self
                    .generation
                    .is_some_and(|id| service.deepseek.active(id)),
                Provider::Codex => false,
            }
    }
}

fn unique(rows: Vec<Value>, id: &str) -> Result<Value, Response> {
    let mut found = rows.into_iter().filter(|row| row["id"] == id);
    let row = found.next().ok_or_else(changed)?;
    if found.next().is_some() {
        return Err(changed());
    }
    Ok(row)
}

async fn target(
    service: &Shared,
    login: &str,
    provider: Provider,
    id: String,
) -> Result<Target, Response> {
    if id.is_empty() || id.len() > 512 || id.chars().any(char::is_control) {
        return Err(invalid());
    }
    let (environment, generation, row) = match provider {
        Provider::Claude if service.claude.session_uuid(&id).is_some() => {
            let store = service.claude.clone();
            let list = tokio::task::spawn_blocking(move || store.list())
                .await
                .map_err(|_| unavailable())?
                .map_err(|_| unavailable())?;
            let row = list
                .sessions
                .iter()
                .find(|row| row.id == id)
                .ok_or_else(changed)?;
            (pins::claude_scope(service), None, json!(row))
        }
        Provider::Claude => {
            let host = claude_ssh::Target::for_session(service, &id)
                .await
                .ok_or_else(invalid)?;
            let ClaudePage::List(list) = host.read(service, ClaudeRead::List {}).await? else {
                return Err(unavailable());
            };
            let row = list
                .sessions
                .iter()
                .find(|row| row.id == id)
                .ok_or_else(changed)?;
            (host.display_scope(), None, host.session(row))
        }
        Provider::Deepseek if deepseek::valid_id(&id) => {
            let entry = service.deepseek.current().ok_or_else(deepseek::disabled)?;
            let rows = service
                .deepseek
                .sessions(entry.generation)
                .await
                .map_err(|_| changed())?;
            (
                pins::scope(provider, entry.identity),
                Some(entry.generation),
                unique(rows, &id)?,
            )
        }
        Provider::Antigravity if super::antigravity::valid_id(&id) => {
            let entry = service
                .antigravity
                .current()
                .ok_or_else(super::antigravity::disabled)?;
            let rows = service
                .antigravity
                .read_waiting(entry.generation, |store| {
                    store
                        .list()
                        .map_err(|_| super::antigravity::Failure::Unavailable)
                })
                .await
                .map_err(|_| changed())?;
            (
                pins::scope(provider, entry.identity),
                Some(entry.generation),
                unique(rows, &id)?,
            )
        }
        Provider::Zcode if super::zcode::valid_id(&id) => {
            let entry = service.zcode.current().ok_or_else(super::zcode::disabled)?;
            let list = service
                .zcode
                .read_waiting(entry.generation, |store| store.list())
                .await
                .map_err(|_| changed())?;
            let row = list
                .sessions
                .iter()
                .find(|row| row.id == id)
                .ok_or_else(changed)?;
            (
                pins::scope(provider, entry.identity),
                Some(entry.generation),
                json!(row),
            )
        }
        _ => return Err(invalid()),
    };
    let group = group(&environment, &row);
    let native_project =
        provider == Provider::Deepseek && row["capabilities"]["organization"] == true;
    let revision = pins::scope(
        provider,
        (
            service.instance,
            login,
            &group,
            &id,
            generation,
            &row["cwd"],
            native_project,
        ),
    );
    let target = Target {
        provider,
        group,
        id,
        revision,
        generation,
        native_project,
    };
    if !target.active(service, login) {
        return Err(changed());
    }
    Ok(target)
}

fn panel(snapshot: DisplaySnapshot, revision: &str) -> Value {
    let choices = |items: Vec<DisplayGroupItem>| -> Vec<Value> {
        items
            .into_iter()
            .map(|item| json!({"id":item.id,"title":item.title}))
            .collect()
    };
    json!({"status":snapshot.status,"scope":snapshot.scope,"sectionScope":snapshot.section_scope,
        "projectId":snapshot.project_id,"sectionId":snapshot.section_id,
        "projects":choices(snapshot.projects),"sections":choices(snapshot.sections),
        "organizationRevision":revision})
}

pub(super) async fn read(
    State(service): State<Shared>,
    Path(provider): Path<Provider>,
    headers: HeaderMap,
    Query(query): Query<Selection>,
) -> Result<Json<Value>, Response> {
    let login = service.auth.session_owner(&headers).ok_or_else(changed)?;
    let target = target(&service, &login, provider, query.session_id).await?;
    let store = service.session_display.clone();
    let group = target.group.clone();
    let id = target.id.clone();
    let snapshot = tokio::task::spawn_blocking(move || store.snapshot(&group, &id))
        .await
        .map_err(|_| unavailable())?
        .map_err(|_| unavailable())?;
    let mut result = panel(snapshot, &target.revision);
    if target.native_project {
        deepseek::projects::panel(
            &service,
            &login,
            target.generation.ok_or_else(changed)?,
            &target.id,
            &mut result,
        )
        .await?;
    }
    if !target.active(&service, &login) {
        return Err(changed());
    }
    Ok(Json(result))
}

pub(super) async fn write(
    State(service): State<Shared>,
    Path(provider): Path<Provider>,
    headers: HeaderMap,
    RawQuery(query): RawQuery,
    input: Result<Json<Request>, JsonRejection>,
) -> Result<Response, Response> {
    if query.is_some() {
        return Err(invalid());
    }
    let Json(request) = input.map_err(|_| invalid())?;
    let action = request.action().ok_or_else(invalid)?;
    let login = service.auth.session_owner(&headers).ok_or_else(changed)?;
    let target = target(&service, &login, provider, request.session_id).await?;
    let id = request.id.to_string();
    if target.native_project {
        match action {
            DisplayChangeKind::CreateProject { .. } => return Err(invalid()),
            DisplayChangeKind::Assign {
                kind: OrganizationKind::Project,
                target_id,
                expected_id,
            } => {
                if !service.local_management {
                    return Err(deepseek::disabled());
                }
                let mutation = OrganizationMutation {
                    kind: OrganizationKind::Project,
                    target_id,
                    expected_id,
                };
                let command = OrganizationCommandInput { id, mutation };
                // The task owns the dispatch and selection locks through read-back,
                // even when the requesting browser has already gone away.
                return tokio::spawn(deepseek::projects::change(
                    service,
                    login,
                    target.generation.ok_or_else(changed)?,
                    target.id,
                    request.expected_state,
                    command,
                ))
                .await
                .map_err(|_| unavailable())?;
            }
            _ => {}
        }
    }
    if request.expected_state != target.revision {
        return Err(changed());
    }
    let guard = service.profile_write_lock.clone().lock_owned().await;
    tokio::task::spawn_blocking(move || {
        let _guard = guard;
        if !target.active(&service, &login) {
            return Err(changed());
        }
        let change = DisplayChange { id, action };
        let snapshot = service
            .session_display
            .change(&target.group, &target.id, &change)
            .map_err(|_| changed())?;
        service.updates.list_changed(provider);
        Ok(Json(panel(snapshot, &target.revision)).into_response())
    })
    .await
    .map_err(|_| unavailable())?
}
