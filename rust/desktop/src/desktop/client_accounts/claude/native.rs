//! Native Claude Desktop configLibrary. We only select immutable entries while
//! all verified Desktop images are stopped. Official login files stay opaque.
mod transaction;

use super::super::{
    ApiArchive, ApiArchiveChange, ApiConnection, ApiDraft, ClientApiProtocol, ClientApiSettings,
    ClientFamily, ClientProfiles, Target,
    native::{Change, Document, Inspection, stopped_images},
};
use super::{Gateway, MAX_BYTES, Selector};
use crate::{
    client_profiles::directory_identity,
    verified_path::{FileIdentity, directory_metadata},
};
use anyhow::{Context, Result, ensure};
use bridge_model_catalog::valid_model_id;
use bridge_platform::LocalDirectoryIdentity;
use bridge_storage::{ClaudeLibraryEntry, unique_json_object};
use serde::Deserialize;
use serde_json::value::RawValue;
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};
use uuid::Uuid;

const CONFIG: &str = "claude_desktop_config.json";
const AMBIGUOUS: &str = "Claude Desktop 配置来源不明确，请检查接入后刷新";
const CHANGED: &str = "Claude Desktop 接入已变化，请刷新列表后重新确认";
const SELECTOR_LIMIT: u64 = 64 * 1024;
const META: &str = "_meta.json";
const MAX_ENTRIES: usize = 1000;

#[derive(PartialEq, Eq)]
struct Owner {
    scope: [u8; 32],
    images: Vec<(PathBuf, FileIdentity)>,
    official: LocalDirectoryIdentity,
    third_party: PathBuf,
    directories: Vec<LocalDirectoryIdentity>,
}

fn unique_root(roots: &[PathBuf]) -> Result<Option<&PathBuf>> {
    let mut selected = None;
    for path in roots {
        if directory_metadata(path)?.is_some() {
            directory_identity(path)?;
            ensure!(selected.replace(path).is_none(), AMBIGUOUS);
        }
    }
    Ok(selected)
}

impl Owner {
    fn stopped(target: &Target, profiles: &ClientProfiles) -> Result<Self> {
        let scope = target.scope(profiles)?;
        let roots = profiles.claude_roots(target.entry.as_deref())?;
        let official_roots: Vec<_> = roots
            .selectors
            .into_iter()
            .filter(|p| !roots.third_party.contains(p))
            .collect();
        let official = directory_identity(unique_root(&official_roots)?.context(AMBIGUOUS)?)?;
        let third_party = unique_root(&roots.third_party)?
            .or_else(|| roots.third_party.first())
            .context(AMBIGUOUS)?
            .clone();
        let mut directories = vec![];
        let parent = third_party.parent().context(AMBIGUOUS)?;
        for dir in [
            parent,
            third_party.as_path(),
            &third_party.join("configLibrary"),
        ] {
            if directory_metadata(dir)?.is_some() {
                directories.push(directory_identity(dir)?);
            }
        }
        // Only a registered independent profile may need a new windows-local parent.
        if directories.is_empty() {
            ensure!(
                parent.file_name().is_some_and(|n| n == "windows-local")
                    && directory_identity(parent.parent().context(AMBIGUOUS)?)? == official,
                AMBIGUOUS
            );
        }
        let images = stopped_images(profiles, ClientFamily::Claude)?;
        ensure!(target.scope(profiles)? == scope, CHANGED);
        Ok(Self {
            scope,
            images,
            official,
            third_party,
            directories,
        })
    }

    fn library(&self) -> PathBuf {
        self.third_party.join("configLibrary")
    }
    fn paths(&self) -> [PathBuf; 3] {
        [
            self.library().join(META),
            self.third_party.join(CONFIG),
            Path::new(&self.official.canonical_path).join(CONFIG),
        ]
    }
    fn entry(&self, id: Uuid) -> PathBuf {
        self.library().join(format!("{id}.json"))
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Index<'a> {
    applied_id: Option<Uuid>,
    #[serde(default, borrow)]
    entries: Vec<&'a RawValue>,
}

impl<'a> Index<'a> {
    fn parse(text: &'a str) -> Result<Self> {
        let index: Self = serde_json::from_str(text).context(AMBIGUOUS)?;
        ensure!(index.entries.len() <= MAX_ENTRIES, AMBIGUOUS);
        let mut ids = HashSet::new();
        for entry in &index.entries {
            let fields = unique_json_object(entry.get())?;
            let id: Uuid = serde_json::from_str(fields.get("id").context(AMBIGUOUS)?.get())?;
            ensure!(!id.is_nil() && ids.insert(id), AMBIGUOUS);
        }
        ensure!(
            index.applied_id.is_none_or(|id| ids.contains(&id)),
            AMBIGUOUS
        );
        Ok(index)
    }
}

struct Current {
    connection: ApiConnection,
    settings: ClientApiSettings,
}

impl Current {
    fn read(id: Uuid, document: &Document) -> Result<Self> {
        let config: Gateway = serde_json::from_str(document.text()?).context(AMBIGUOUS)?;
        let protocol = config.protocol().context(AMBIGUOUS)?;
        let key = config.inference_gateway_api_key.context(AMBIGUOUS)?;
        let connection = ApiConnection::new(&config.inference_gateway_base_url, key)?;
        ensure!(
            !connection.base_url.contains(connection.key.as_str()),
            AMBIGUOUS
        );
        let mut models = vec![];
        let mut seen = HashSet::new();
        ensure!(
            (1..=200).contains(&config.inference_models.len()),
            AMBIGUOUS
        );
        for model in &config.inference_models {
            let name = model
                .as_str()
                .or_else(|| model["name"].as_str())
                .context(AMBIGUOUS)?;
            ensure!(
                valid_model_id(name)
                    && !name.contains(connection.key.as_str())
                    && seen.insert(name),
                AMBIGUOUS
            );
            models.push(name.to_owned());
        }
        let library = Some(ClaudeLibraryEntry {
            id,
            imported_digest: document.digest(),
        });
        Ok(Self {
            connection,
            settings: ClientApiSettings {
                protocol,
                models,
                library,
            },
        })
    }

    fn matches(&self, archive: &ApiArchive) -> Vec<String> {
        archive.matching_client_ids(
            &self.connection.base_url,
            &self.connection.key,
            self.settings.protocol,
            &self.settings.models,
        )
    }
}

struct Snapshot {
    documents: [Document; 3],
    applied: Option<Document>,
}

impl Snapshot {
    fn read(owner: &Owner) -> Result<Self> {
        let [meta, third, primary] = owner.paths();
        let documents = [
            Document::read(&meta, MAX_BYTES)?,
            Document::read(&third, SELECTOR_LIMIT)?,
            Document::read(&primary, SELECTOR_LIMIT)?,
        ];
        let index = Index::parse(documents[0].text()?)?;
        let applied = index
            .applied_id
            .map(|id| Document::read(&owner.entry(id), MAX_BYTES))
            .transpose()?;
        ensure!(
            applied.as_ref().is_none_or(|doc| doc.file.is_some()),
            AMBIGUOUS
        );
        Ok(Self { documents, applied })
    }
    fn current(&self) -> Result<Option<Current>> {
        let mut mode = None;
        for doc in &self.documents[1..] {
            let selector: Selector = serde_json::from_str(doc.text()?).context(AMBIGUOUS)?;
            if let Some(next) = selector.deployment_mode {
                ensure!(
                    matches!(next.as_str(), "1p" | "3p")
                        && mode.as_ref().is_none_or(|m| m == &next),
                    AMBIGUOUS
                );
                mode = Some(next);
            }
        }
        if mode.as_deref() != Some("3p") {
            return Ok(None);
        }
        let id = Index::parse(self.documents[0].text()?)?
            .applied_id
            .context(AMBIGUOUS)?;
        Current::read(id, self.applied.as_ref().context(AMBIGUOUS)?).map(Some)
    }
    fn identities(&self) -> [Option<FileIdentity>; 4] {
        let [a, b, c] = self.documents.each_ref().map(|d| d.file);
        [a, b, c, self.applied.as_ref().and_then(|d| d.file)]
    }
    fn digest(&self, owner: &Owner) -> Result<[u8; 32]> {
        Self::fingerprint(
            owner,
            self.documents.each_ref().map(Document::digest),
            self.applied.as_ref().and_then(Document::digest),
        )
    }
    fn fingerprint(
        owner: &Owner,
        documents: [Option<[u8; 32]>; 3],
        gateway: Option<[u8; 32]>,
    ) -> Result<[u8; 32]> {
        let mut hash = Sha256::new();
        hash.update(b"bridge:stopped-claude-api:v1\0");
        hash.update(owner.scope);
        hash.update(serde_json::to_vec(&(
            &owner.official.object_id,
            &owner.third_party,
            documents,
            gateway,
        ))?);
        Ok(hash.finalize().into())
    }
}

pub(in crate::desktop::client_accounts) struct Review {
    owner: Owner,
    identities: [Option<FileIdentity>; 4],
    digest: [u8; 32],
}

impl Review {
    pub(in crate::desktop::client_accounts) fn digest(&self) -> [u8; 32] {
        self.digest
    }

    pub(in crate::desktop::client_accounts) fn inspect(
        target: &Target,
        profiles: &ClientProfiles,
        archive: &ApiArchive,
        journal: &bridge_storage::AccountSwitchJournal,
        pending: Option<&bridge_storage::AccountSwitchSnapshot>,
    ) -> Result<Inspection<Self>> {
        let owner = Owner::stopped(target, profiles)?;
        let snapshot = Snapshot::read(&owner)?;
        // The two selectors can legitimately disagree between replacements.
        // Only the original transaction can account for this intermediate state.
        let current = if let Some(receipt) = pending {
            transaction::check_recovery(&owner, &snapshot, journal, receipt)?;
            None
        } else {
            snapshot.current()?
        };
        let active = current
            .as_ref()
            .map(|item| item.matches(archive))
            .unwrap_or_default();
        let review = Self {
            identities: snapshot.identities(),
            digest: snapshot.digest(&owner)?,
            owner,
        };
        Ok(Inspection {
            review,
            active,
            configured: current.is_some(),
        })
    }

    pub(in crate::desktop::client_accounts) fn check_sync_source(
        &self,
        target: &Target,
        profiles: &ClientProfiles,
        revision: &str,
        id: &str,
    ) -> Result<()> {
        let archive = ApiArchive::read(&profiles.directory, self.owner.scope)?;
        archive.require_revision(revision)?;
        let (name, connection, settings) = archive.saved_client_api(id)?;
        ensure!(
            name.chars().count() <= 80,
            "本机 CLI 接入名称最多 80 个字符"
        );
        let matches = archive.matching_client_ids(
            &connection.base_url,
            &connection.key,
            settings.protocol,
            &settings.models,
        );
        ensure!(matches.len() == 1, AMBIGUOUS);
        let current = self.verify(target, profiles)?.current()?;
        ensure!(
            !current.is_some_and(|c| c.matches(&archive).iter().any(|old| old == id)),
            CHANGED
        );
        Ok(())
    }

    fn verify(&self, target: &Target, profiles: &ClientProfiles) -> Result<Snapshot> {
        ensure!(Owner::stopped(target, profiles)? == self.owner, CHANGED);
        let snapshot = Snapshot::read(&self.owner)?;
        ensure!(
            snapshot.identities() == self.identities
                && snapshot.digest(&self.owner)? == self.digest,
            CHANGED
        );
        Ok(snapshot)
    }

    pub(in crate::desktop::client_accounts) fn apply(
        &self,
        target: &Target,
        profiles: &ClientProfiles,
        revision: &str,
        request: Uuid,
        change: Change,
    ) -> Result<ApiArchive> {
        match change {
            Change::Recover => transaction::resume(self, target, profiles, revision, request),
            Change::Import { name } => {
                let current = self.verify(target, profiles)?.current()?.context(CHANGED)?;
                let archive = ApiArchive::read(&profiles.directory, self.owner.scope)?;
                archive.require_revision(revision)?;
                let id = current.matches(&archive).into_iter().next();
                let ApiConnection {
                    base_url,
                    key: api_key,
                } = current.connection;
                ensure!(!name.contains(api_key.as_str()), AMBIGUOUS);
                let change = ApiArchiveChange::SaveClientApi {
                    name,
                    draft: ApiDraft {
                        id,
                        base_url,
                        api_key,
                    },
                    settings: current.settings,
                };
                ApiArchive::update(
                    &profiles.directory,
                    self.owner.scope,
                    revision,
                    change,
                    || self.verify(target, profiles).map(|_| ()),
                )
            }
            Change::Switch { id } => {
                transaction::switch(self, target, profiles, revision, request, &id)
            }
        }
    }
}
