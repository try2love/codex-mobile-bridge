//! CLI creation is separate from both passive discovery and live turn writes.
use crate::{Query, Remote, Response};
use anyhow::{Result, bail, ensure};
use bridge_domain::{CreationSelection, ModelCatalog};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Deserialize, Serialize)]
#[serde(tag = "operation", rename_all = "camelCase", deny_unknown_fields)]
pub enum CreationQuery {
    Projects {},
    Models {
        project: String,
    },
    Create {
        request: Uuid,
        project: String,
        title: String,
        selection: CreationSelection,
    },
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CliProject {
    pub key: String,
    pub name: String,
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub enum CreationReply {
    Projects {
        projects: Vec<CliProject>,
    },
    Models {
        catalog: ModelCatalog,
        identity: String,
    },
    Created {
        request: Uuid,
        thread: Uuid,
        replayed: bool,
    },
}

fn valid_key(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

impl CreationQuery {
    pub fn validate(&self) -> Result<()> {
        match self {
            Self::Projects {} => (),
            Self::Models { project } => ensure!(valid_key(project), "无效的 CLI 项目标识"),
            Self::Create {
                request,
                project,
                title,
                selection,
            } => {
                ensure!(!request.is_nil() && valid_key(project), "无效的创建请求");
                ensure!(
                    title.chars().count() <= 120 && !title.chars().any(char::is_control),
                    "无效的聊天名称"
                );
                ensure!(
                    valid_key(&selection.model_catalog_identity),
                    "请重新读取新建模型目录"
                );
                ensure!(
                    !selection.model.is_empty()
                        && selection.model.len() <= 1024
                        && selection
                            .effort
                            .as_ref()
                            .is_none_or(|effort| effort.len() <= 128),
                    "模型选择无效"
                );
            }
        }
        Ok(())
    }
}

#[async_trait::async_trait]
pub trait RemoteCreator: Send + Sync {
    async fn creation(&self, target: [u8; 32], operation: CreationQuery) -> Result<CreationReply>;
}

#[async_trait::async_trait]
impl RemoteCreator for Remote {
    async fn creation(&self, target: [u8; 32], operation: CreationQuery) -> Result<CreationReply> {
        operation.validate()?;
        let request = match &operation {
            CreationQuery::Create { request, .. } => Some(*request),
            _ => None,
        };
        let projects = matches!(operation, CreationQuery::Projects {});
        let Response::Creation(reply) = self.call(Query::Creation { target, operation }).await?
        else {
            bail!("远端新建会话不可用")
        };
        match &reply {
            CreationReply::Projects { projects: rows } => {
                ensure!(projects && rows.len() <= 200);
                let mut keys = std::collections::HashSet::new();
                for row in rows {
                    ensure!(
                        valid_key(&row.key)
                            && keys.insert(&row.key)
                            && !row.name.trim().is_empty()
                            && row.name.len() <= 1024
                            && !row.name.chars().any(char::is_control)
                    );
                }
            }
            CreationReply::Models { catalog, identity } => {
                ensure!(
                    !projects
                        && request.is_none()
                        && valid_key(identity)
                        && catalog.kind == "models"
                );
            }
            CreationReply::Created {
                request: returned,
                thread,
                ..
            } => {
                ensure!(
                    Some(*returned) == request && !thread.is_nil(),
                    "远端创建回执不匹配"
                );
            }
        }
        Ok(reply)
    }
}
