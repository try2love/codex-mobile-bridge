//! Explicit Desktop-to-WSL import. Only the public selection crosses the
//! renderer boundary. The helper receives a normal, revision-checked SaveApi.
use super::{api_accounts, client_accounts::native::Reviews};
use crate::client_profiles::ClientProfiles;
use anyhow::{Context, Result, ensure};
use bridge_domain::WslProvider;
use bridge_storage::{ApiArchive, ClientApiProtocol, SavedApiRow, WslProfile};
use bridge_transport::WslAccountChange;
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

pub(crate) struct Sources(pub(super) Reviews);

#[derive(Deserialize)]
#[serde(
    tag = "operation",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub(crate) enum Import {
    ImportSources {},
    ImportApi {
        source_id: String,
        source_identity: String,
    },
}

pub(crate) enum Prepared {
    List(Value),
    Change(WslAccountChange),
}

const CHANGED: &str = "本机 API 来源或所选 WSL 配置已变化，请重新选择";

fn model_and_scheme(row: &SavedApiRow, provider: WslProvider) -> Option<(&str, &'static str)> {
    if row.name.chars().count() > 80 {
        return None;
    }
    match (&row.client, provider) {
        (None, WslProvider::Codex) => Some((&row.model, "bearer")),
        (Some(client), WslProvider::Claude) => {
            let scheme = match client.protocol {
                ClientApiProtocol::ClaudeBearer => "bearer",
                ClientApiProtocol::ClaudeKey => "x-api-key",
                _ => return None,
            };
            Some((client.models.first()?, scheme))
        }
        _ => None,
    }
}

impl Sources {
    pub(crate) fn prepare(
        &self,
        profiles: &ClientProfiles,
        provider: WslProvider,
        target: &WslProfile,
        revision: &str,
        request: Import,
    ) -> Result<Prepared> {
        let list = |sources: Vec<Value>| {
            Prepared::List(json!({"entry":target.id, "provider":provider, "sources":sources}))
        };
        let (archive, source, active) = match provider {
            WslProvider::Codex => {
                let scope = api_accounts::scope(profiles, "desktop")?;
                let archive = ApiArchive::read(&profiles.directory, scope)?;
                ensure!(api_accounts::scope(profiles, "desktop")? == scope, CHANGED);
                (archive, "desktop-codex", None)
            }
            WslProvider::Claude => {
                let Some((archive, id, digest)) = self.0.claude_import_source(profiles)? else {
                    ensure!(matches!(request, Import::ImportSources {}), CHANGED);
                    return Ok(list(vec![]));
                };
                (archive, "desktop-claude", Some((id, digest)))
            }
        };
        // Both archive revisions include the underlying directory identity.
        // The Claude Desktop digest additionally pins the selected library entry.
        let mut selection = Sha256::new();
        selection.update(b"bridge:wsl-import:v1\0");
        selection.update(serde_json::to_vec(&(
            provider,
            target,
            revision,
            archive.revision(),
            &active,
        ))?);
        let identity = |id: &str| hex::encode(selection.clone().chain_update(id).finalize());
        let eligible = |row: &SavedApiRow| active.as_ref().is_none_or(|(id, _)| *id == row.id);
        match request {
            Import::ImportSources {} => {
                let rows = archive
                    .into_rows()
                    .into_iter()
                    .filter(eligible)
                    .filter(|row| model_and_scheme(row, provider).is_some())
                    .map(|row| {
                        json!({
                            "id":format!("{source}:{}", row.id), "name":row.name,
                            "source":source, "sourceIdentity":identity(&row.id)
                        })
                    })
                    .collect();
                Ok(list(rows))
            }
            Import::ImportApi {
                source_id,
                source_identity,
            } => {
                let id = source_id
                    .strip_prefix(source)
                    .and_then(|suffix| suffix.strip_prefix(':'))
                    .context(CHANGED)?;
                ensure!(id.len() == 32 && source_identity == identity(id), CHANGED);
                let connection = match provider {
                    WslProvider::Codex => archive.saved_connection(id)?,
                    WslProvider::Claude => archive.saved_client_api(id)?.1,
                };
                let row = archive
                    .into_rows()
                    .into_iter()
                    .filter(eligible)
                    .find(|row| row.id == id)
                    .context(CHANGED)?;
                let (model, scheme) = model_and_scheme(&row, provider).context(CHANGED)?;
                Ok(Prepared::Change(WslAccountChange::SaveApi {
                    id: None,
                    model: model.to_owned(),
                    auth_scheme: scheme.into(),
                    name: row.name,
                    base_url: connection.base_url,
                    api_key: connection.key.to_string(),
                }))
            }
        }
    }
}
