//! A list ticket retains the identity of the old account directory and a
//! commitment to each eligible row. Only the selected credential is reopened.
use super::{CHANGED, ClientProfiles, Image};
use anyhow::{Context, Result, ensure};
use bridge_platform::LocalDirectoryIdentity;
use bridge_storage::{
    ApiConnection, LegacyAccountRow, LegacyApiAccount, LegacyChatGptAccount, LegacyCredential,
    LegacyCredentialState, inspect_legacy_account_credentials, read_legacy_api_account,
    read_legacy_chatgpt_account,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{collections::HashMap, path::Path};
use zeroize::Zeroizing;

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum Binding {
    Api([u8; 32]),
    ChatGpt([u8; 32]),
}

impl Binding {
    fn api(row: &LegacyApiAccount) -> Result<Self> {
        let model = row.model().context(CHANGED)?;
        ensure!(bridge_codex::accounts::valid_model_id(model), CHANGED);
        let api = connection(row)?;
        let mut hash = Sha256::new();
        hash.update(serde_json::to_vec(&(
            row.id(),
            row.name(),
            api.base_url,
            model,
        ))?);
        hash.update(api.key.as_bytes());
        Ok(Self::Api(hash.finalize().into()))
    }

    fn chatgpt(row: &LegacyChatGptAccount) -> Result<Self> {
        let mut hash = Sha256::new();
        hash.update(serde_json::to_vec(&(row.id(), row.name(), row.email()))?);
        hash.update(row.native_login()?);
        Ok(Self::ChatGpt(hash.finalize().into()))
    }
}

fn connection(row: &LegacyApiAccount) -> Result<ApiConnection> {
    ApiConnection::new(row.base_url(), Zeroizing::new(row.api_key().to_owned()))
}

#[derive(Default)]
pub(in crate::desktop) struct Choices {
    directory: Option<LocalDirectoryIdentity>,
    pub(super) rows: HashMap<String, Binding>,
    pub(super) routes: HashMap<String, (String, String)>,
}

impl Choices {
    pub(in crate::desktop) fn inspect(
        &mut self,
        profiles: &ClientProfiles,
        accounts: &Path,
        rows: &[LegacyAccountRow],
    ) -> Result<HashMap<String, LegacyCredentialState>> {
        let directory = profiles.saved_codex_accounts().ok();
        let mut choices = HashMap::new();
        let mut routes = HashMap::new();
        let states = inspect_legacy_account_credentials(accounts, rows, |credential| {
            if directory.is_none() {
                return;
            }
            let (id, binding) = match credential {
                LegacyCredential::Api(row) => {
                    let binding = Binding::api(row);
                    if let (Ok(_), Some(model)) = (&binding, row.model()) {
                        routes.insert(
                            row.id().to_owned(),
                            (row.base_url().to_owned(), model.to_owned()),
                        );
                    }
                    (row.id(), binding)
                }
                LegacyCredential::ChatGpt(row) => (row.id(), Binding::chatgpt(row)),
            };
            if let Ok(binding) = binding {
                choices.insert(id.to_owned(), binding);
            }
        })?;
        if directory.is_some() && directory == profiles.saved_codex_accounts().ok() {
            self.directory = directory;
            self.rows = choices;
            self.routes = routes;
        }
        Ok(states)
    }

    pub(super) fn authorize(&mut self, rows: &mut [Value], baseline: &Image) -> Result<()> {
        if self
            .rows
            .values()
            .any(|row| matches!(row, Binding::ChatGpt(_)))
            && baseline.native()?.chatgpt_config().is_err()
        {
            self.rows.retain(|_, row| matches!(row, Binding::Api(_)));
        }
        for row in rows {
            if row["credentialState"] == "verified"
                && row["id"]
                    .as_str()
                    .is_some_and(|id| self.rows.contains_key(id))
            {
                row["savedSelectable"] = json!(true);
            }
        }
        Ok(())
    }

    pub(super) fn target(
        &self,
        profiles: &ClientProfiles,
        original: &Image,
        id: &str,
        binding: Binding,
    ) -> Result<Image> {
        let source = self.directory.as_ref().context(CHANGED)?;
        ensure!(profiles.saved_codex_accounts()? == *source, CHANGED);
        let _pin = super::super::pin_directory(source)?;
        let accounts = Path::new(&source.canonical_path);
        let target = match binding {
            Binding::Api(_) => {
                let row = read_legacy_api_account(accounts, id)?;
                ensure!(Binding::api(&row)? == binding, CHANGED);
                original.api(connection(&row)?, row.model().context(CHANGED)?)?
            }
            Binding::ChatGpt(_) => {
                let row = read_legacy_chatgpt_account(accounts, id)?;
                ensure!(Binding::chatgpt(&row)? == binding, CHANGED);
                original.chatgpt(row.auth_json())?
            }
        };
        ensure!(profiles.saved_codex_accounts()? == *source, CHANGED);
        Ok(target)
    }
}
