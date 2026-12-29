use super::super::{
    RemoteLibrary, claude_ssh, codex_images, decorate_live, remote_entry, timeline,
};
use super::{Gateway, changed, digest, error, invalid, projection::Row};
use axum::{http::StatusCode, response::Response};
use bridge_app::Library;
use bridge_codex::Codex;
use bridge_domain::claude::{ClaudePage, ClaudeRead, ClaudeSyncPage, ClaudeSyncRole};
use serde_json::{Value, json};
use std::time::Duration;
use uuid::Uuid;

pub(super) enum Source {
    Codex {
        id: Uuid,
        remote: Option<RemoteLibrary>,
        login: String,
    },
    Claude {
        id: String,
        remote: Option<claude_ssh::Target>,
        login: String,
    },
    Deepseek {
        id: String,
        generation: Uuid,
        identity: String,
        login: String,
    },
    Antigravity {
        id: String,
        generation: Uuid,
        identity: String,
        login: String,
    },
    Zcode {
        id: String,
        generation: Uuid,
        identity: String,
    },
}

pub(super) struct Batch {
    pub epoch: String,
    pub before: Option<String>,
    pub reset: bool,
    pub rows: Vec<Row>,
    pub meta: Value,
}

pub(super) struct Locator {
    key: String,
    version: String,
    cursor: String,
}

fn library<'a>(service: &'a Gateway, remote: &'a Option<RemoteLibrary>) -> &'a dyn Library {
    match remote {
        Some(remote) => remote.library.as_ref(),
        None => service.library.as_ref(),
    }
}

fn unavailable() -> Response {
    error(StatusCode::SERVICE_UNAVAILABLE, "暂时无法读取会话历史")
}

async fn claude_page(
    service: &Gateway,
    id: &str,
    remote: Option<&claude_ssh::Target>,
    before: Option<String>,
    limit: usize,
) -> Result<Option<ClaudeSyncPage>, Response> {
    if let Some(target) = remote {
        let query = ClaudeRead::Sync {
            id: id.to_owned(),
            before,
            limit,
        };
        return match target.read(service, query).await? {
            ClaudePage::Sync(page) if page.session.id == id => Ok(Some(*page)),
            ClaudePage::Changed => Ok(None),
            _ => Err(changed()),
        };
    }
    let store = service.claude.clone();
    let session = id.to_owned();
    let continuing = before.is_some();
    let detail = tokio::time::timeout(
        Duration::from_secs(5),
        tokio::task::spawn_blocking(move || store.sync_history(&session, before.as_deref(), limit)),
    )
    .await
    .map_err(|_| unavailable())?
    .map_err(|_| unavailable())?;
    match detail {
        Ok(detail) if detail.session.id == id => Ok(Some(detail)),
        Err(_) if continuing => Ok(None),
        _ => Err(error(StatusCode::NOT_FOUND, "Claude 会话历史不可用")),
    }
}

impl Source {
    pub fn is_desktop(&self) -> bool {
        !matches!(self, Self::Codex { .. })
    }

    pub fn binding(&self, owner: &str) -> String {
        match self {
            Self::Codex { id, remote, .. } => digest((
                owner,
                "codex",
                id,
                remote.as_ref().map(|r| (&r.host_id, &r.read_scope)),
            )),
            Self::Claude { id, .. } => digest((owner, "claude", id)),
            Self::Deepseek {
                id,
                generation,
                identity,
                ..
            } => digest((
                owner,
                "deepseek",
                id,
                identity,
                (!owner.is_empty()).then_some(generation),
            )),
            Self::Antigravity {
                id,
                generation,
                identity,
                ..
            } => digest((
                owner,
                "antigravity",
                id,
                identity,
                (!owner.is_empty()).then_some(generation),
            )),
            Self::Zcode {
                id,
                generation,
                identity,
            } => {
                // Persisted body keys survive service restarts. In-flight reads
                // must not survive disable/re-enable, even on the same profile.
                digest((
                    owner,
                    "zcode",
                    id,
                    identity,
                    (!owner.is_empty()).then_some(generation),
                ))
            }
        }
    }

    pub fn checkpoint(&self, service: &Gateway) -> Option<Value> {
        match self {
            Self::Codex {
                id, remote: None, ..
            } => service.mobile_events.chat_checkpoint(*id),
            Self::Claude {
                id, remote: None, ..
            } => service
                .mobile_events
                .desktop_checkpoint(crate::notifications::CLAUDE_HOST, id),
            Self::Deepseek { id, .. } => service
                .mobile_events
                .desktop_checkpoint(crate::notifications::DEEPSEEK_HOST, id),
            _ => None,
        }
    }

    pub async fn load(
        &self,
        service: &Gateway,
        before: Option<String>,
        limit: u16,
    ) -> Result<Batch, Response> {
        match self {
            Self::Codex { id, remote, .. } => {
                let page = tokio::time::timeout(
                    Duration::from_secs(35),
                    library(service, remote).history_page(*id, before, limit),
                )
                .await
                .map_err(|_| unavailable())?
                .map_err(|_| error(StatusCode::NOT_FOUND, "会话历史不可用"))?;
                if page.session.id != *id
                    || page.epoch.is_empty()
                    || page.rows.len() > usize::from(limit)
                    || page.has_more && page.before.as_deref().is_none_or(str::is_empty)
                {
                    return Err(changed());
                }
                let meta = timeline::history_meta(&page);
                let epoch = digest((&page.epoch, &page.session));
                let scope = self.binding("");
                let rows = page
                    .rows
                    .into_iter()
                    .map(|row| {
                        let mut value = timeline::history_row(&row);
                        if remote.is_none() {
                            codex_images::project(service, *id, &row, &mut value);
                        }
                        let locator = row.truncated.then_some(Locator {
                            key: row.key,
                            version: row.version,
                            cursor: row.cursor,
                        });
                        Row::new(&scope, value, locator)
                    })
                    .collect();
                Ok(Batch {
                    epoch,
                    before: page.before.filter(|_| page.has_more),
                    reset: page.reset,
                    rows,
                    meta,
                })
            }
            Self::Deepseek { id, generation, .. } => {
                let result = super::super::deepseek::page(
                    service,
                    *generation,
                    id.clone(),
                    before,
                    usize::from(limit),
                )
                .await;
                let page = match result {
                    Ok(page) => page,
                    Err(response) if response.status() == StatusCode::CONFLICT => {
                        return Ok(Batch {
                            epoch: String::new(),
                            before: None,
                            reset: true,
                            rows: vec![],
                            meta: Value::Null,
                        });
                    }
                    Err(response) => return Err(response),
                };
                let scope = self.binding("");
                Ok(Batch {
                    epoch: page.revision,
                    before: page.before,
                    reset: false,
                    rows: page
                        .messages
                        .into_iter()
                        .map(|message| Row::new(&scope, message, None))
                        .collect(),
                    meta: page.session,
                })
            }
            Self::Antigravity {
                id,
                generation,
                login,
                ..
            } => {
                let page = super::super::antigravity::page(
                    service,
                    login,
                    *generation,
                    id.clone(),
                    before,
                    usize::from(limit),
                )
                .await?;
                let scope = self.binding("");
                Ok(Batch {
                    epoch: page.revision,
                    before: page.before,
                    reset: false,
                    rows: page
                        .messages
                        .into_iter()
                        .map(|message| Row::new(&scope, message, None))
                        .collect(),
                    meta: page.session,
                })
            }
            Self::Zcode { id, generation, .. } => {
                let session = id.clone();
                let options = bridge_zcode::SavedDetailOptions {
                    history_before: before,
                    history_limit: Some(usize::from(limit)),
                    history_sync: true,
                };
                let detail = service
                    .zcode
                    .read(*generation, move |store| store.detail(&session, &options))
                    .await
                    .map_err(super::super::zcode::unavailable)?;
                if detail.session.id != *id || detail.session.index_only {
                    return Err(changed());
                }
                let mut meta = json!(detail.session);
                meta["access"] = super::super::zcode::access();
                let epoch = digest((&meta, detail.history.revision.ok_or_else(changed)?));
                let scope = self.binding("");
                let mut rows = Vec::with_capacity(detail.messages.len());
                for message in detail.messages {
                    let mut data = json!(message);
                    data["key"] = json!(message.id);
                    if message.turn_id.is_none() {
                        data["turnId"] = json!(message.id);
                    }
                    if message.turn_status.as_deref() == Some("completed")
                        && message.phase.is_none()
                    {
                        data["phase"] = json!("final_answer");
                    }
                    if message.kind.is_none() {
                        data["kind"] = json!(if message.role == "user" {
                            "userMessage"
                        } else {
                            "agentMessage"
                        });
                    }
                    if message.attachments.is_none() {
                        data["attachments"] = json!([]);
                    }
                    data["truncated"] = json!(false);
                    rows.push(Row::new(&scope, data, None));
                }
                Ok(Batch {
                    epoch,
                    before: detail.history.before,
                    reset: false,
                    rows,
                    meta,
                })
            }
            Self::Claude { id, remote, .. } => {
                let Some(detail) =
                    claude_page(service, id, remote.as_ref(), before, usize::from(limit)).await?
                else {
                    return Ok(Batch {
                        epoch: String::new(),
                        before: None,
                        reset: true,
                        rows: vec![],
                        meta: Value::Null,
                    });
                };
                let scope = self.binding("");
                let rows = detail
                    .rows
                    .into_iter()
                    .map(|message| {
                        let mut value = json!({"role":message.role, "key":message.key,
                        "turnId":message.turn, "attachments":[],"truncated":false});
                        if let Some(command) = message.command {
                            let length = command.chars().count();
                            value["kind"] = json!("commandExecution");
                            value["title"] = json!("执行命令");
                            value["activityInputLength"] = json!(length);
                            value["activityOutputOffset"] = json!(length + 2);
                            value["text"] = Value::String(format!("{command}\n\n{}", message.text));
                        } else {
                            value["kind"] = json!(if message.role == ClaudeSyncRole::User {
                                "userMessage"
                            } else {
                                "agentMessage"
                            });
                            value["text"] = Value::String(message.text);
                        }
                        if message.role == ClaudeSyncRole::Assistant {
                            value["model"] = json!(message.model);
                            value["effort"] = json!(message.effort);
                        }
                        if message.completed {
                            value["turnStatus"] = json!("completed");
                            value["phase"] = json!("final_answer");
                            if let (Some(start), Some(end)) =
                                (message.turn_started_at, message.turn_completed_at)
                            {
                                value["turnStartedAt"] = json!(start);
                                value["turnCompletedAt"] = json!(end);
                            }
                        }
                        if let Some(timestamp) = message.timestamp {
                            value["timestamp"] = json!(timestamp);
                        }
                        Row::new(&scope, value, None)
                    })
                    .collect();
                let meta = match remote {
                    Some(target) => target.session(&detail.session),
                    None => json!(detail.session),
                };
                Ok(Batch {
                    epoch: detail.session_guard,
                    before: detail.history.before,
                    reset: false,
                    rows,
                    meta,
                })
            }
        }
    }

    pub async fn decorate(&self, service: &Gateway, epoch: &str, meta: &mut Value) {
        match self {
            Self::Codex {
                id,
                remote: None,
                login,
            } => {
                decorate_live(service, *id, meta, Some(login)).await;
                #[cfg(test)]
                if let Some(observe) = service.history_scans.test_observer {
                    let turn = observe(&service.profile.codex_home, *id);
                    meta["connected"] = json!(true);
                    meta["status"] = json!(if turn.is_some() { "active" } else { "idle" });
                    meta["activeTurnId"] = json!(turn);
                }
            }
            Self::Codex {
                remote: Some(remote),
                ..
            } => remote_entry(
                meta,
                &remote.host_id,
                remote.wsl,
                remote.wsl && remote.writer.is_some(),
            ),
            Self::Deepseek {
                id,
                generation,
                login,
                ..
            } => {
                super::super::deepseek::decorate(service, login, *generation, id, meta).await;
            }
            Self::Antigravity {
                id,
                generation,
                login,
                ..
            } => {
                super::super::antigravity::decorate(service, login, *generation, id, meta).await;
            }
            Self::Zcode { id, generation, .. } => {
                if super::super::zcode::workspace_root(service, id, *generation)
                    .await
                    .is_ok()
                {
                    meta["access"]["workspaceScope"] = json!("project");
                }
            }
            Self::Claude {
                remote: Some(_), ..
            } => {}
            Self::Claude {
                id,
                login,
                remote: None,
            } => {
                super::super::claude_control::decorate(service, login, id, epoch, meta).await;
                if crate::workspace::claude_workspace_root(service, id)
                    .await
                    .is_ok()
                {
                    meta["access"]["workspaceScope"] = json!("project");
                }
            }
        }
    }

    pub fn version(&self, epoch: &str, meta: &Value) -> String {
        // The amount read depends on the requested range, not on the source revision.
        let mut control = meta.clone();
        control.as_object_mut().unwrap().remove("historyComplete");
        digest((self.binding(""), epoch, control))
    }

    pub async fn watch(&self, service: &Gateway) -> Result<String, Response> {
        let mut batch = self.load(service, None, 1).await?;
        self.decorate(service, &batch.epoch, &mut batch.meta).await;
        Ok(self.version(&batch.epoch, &batch.meta))
    }

    pub fn attach_meta(&self, page: &mut Value, mut meta: Value, checkpoint: Option<Value>) {
        if self.is_desktop() {
            page["connected"] = json!(matches!(self, Self::Claude { .. }));
            page["readOnly"] = json!(true);
            if matches!(self, Self::Claude { remote: None, .. })
                && meta["controlRevision"].is_string()
            {
                page["readOnly"] = meta["readOnly"].clone();
                page["draftAccountIdentity"] = meta["draftAccountIdentity"].clone();
            }
            if matches!(self, Self::Antigravity { .. } | Self::Deepseek { .. }) {
                page["connected"] = meta["connected"].clone();
                page["readOnly"] = meta["readOnly"].clone();
                page["draftAccountIdentity"] = meta["draftAccountIdentity"].clone();
                page["modelCatalogIdentity"] = meta["modelCatalogIdentity"].clone();
                if let Some(queued) = meta.as_object_mut().unwrap().remove("queued") {
                    page["queued"] = queued;
                }
            }
            page["capabilities"] = meta["capabilities"].clone();
            page["session"] = meta.clone();
            if let Some(checkpoint) = checkpoint {
                page["notificationRead"] = checkpoint;
            }
        } else {
            meta["historyComplete"] = json!(page["hasMore"] == false && page["reset"] == false);
            if let Some(checkpoint) = checkpoint {
                meta["notificationRead"] = checkpoint;
            }
        }
        page["meta"] = meta;
    }

    pub async fn body(
        &self,
        service: &Gateway,
        row: &Row,
        offset: usize,
        file: Option<usize>,
        condition: Option<&str>,
    ) -> Result<Value, Response> {
        let mut result = json!({"key":row.key(),"version":row.version(),"files":[]});
        if let Some(index) = file {
            if row.data["kind"] != "fileChange" || row.data["activityFiles"].get(index).is_none() {
                return Err(invalid());
            }
            // The native projection authorizes statistics only. Never read a patch from the workspace.
            return Ok(
                json!({"key":row.key(),"version":row.version(),"fileIndex":index,"available":false,"text":"","offset":0,"next":null}),
            );
        }
        for name in [
            "activityType",
            "commandActions",
            "activityInputLength",
            "activityOutputOffset",
            "attachments",
        ] {
            if let Some(value) = row.data.get(name) {
                result[name] = value.clone();
            }
        }
        let (text, next) =
            if let (Self::Codex { id, remote, .. }, Some(native)) = (self, &row.native) {
                let cap = if remote.is_some() {
                    6000
                } else {
                    Codex::SYNC_BODY_CHARS
                };
                let detail = tokio::time::timeout(Duration::from_secs(35), async {
                    let cursor = native.cursor.clone();
                    let version = native.version.clone();
                    match remote {
                        Some(remote) => {
                            remote
                                .library
                                .history_detail(*id, cursor, version, offset)
                                .await
                        }
                        None => service.codex.sync_body(*id, cursor, version, offset).await,
                    }
                })
                .await
                .map_err(|_| unavailable())?
                .map_err(|_| changed())?;
                if detail.key != native.key
                    || detail.version != native.version
                    || detail.offset != offset
                    || detail.text.chars().count() > cap
                    || detail
                        .next
                        .is_some_and(|n| n <= offset || n != offset + detail.text.chars().count())
                {
                    return Err(changed());
                }
                if let Some(length) = detail.activity_input_length {
                    result["activityInputLength"] = json!(length);
                }
                if let Some(start) = detail.activity_output_offset {
                    result["activityOutputOffset"] = json!(start);
                }
                if remote.is_none() {
                    codex_images::detail(service, *id, &native.cursor, &detail, &mut result);
                }
                (detail.text, detail.next)
            } else {
                let text = row.data["text"].as_str().unwrap_or_default();
                let mut chars = text.chars().skip(offset);
                let chunk = chars
                    .by_ref()
                    .take(Codex::SYNC_BODY_CHARS)
                    .collect::<String>();
                if offset > 0 && chunk.is_empty() && text.chars().count() < offset {
                    return Err(invalid());
                }
                let next = chars.next().map(|_| offset + Codex::SYNC_BODY_CHARS);
                (chunk, next)
            };
        if condition == Some(row.version()) {
            result["notModified"] = json!(true);
            result["reusedBytes"] = json!(text.len());
        } else {
            result["offset"] = json!(offset);
            result["next"] = json!(next);
            result["text"] = json!(text);
        }
        Ok(result)
    }
}
