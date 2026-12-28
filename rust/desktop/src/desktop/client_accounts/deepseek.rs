//! DSH Desktop only. The custom Harness runner has its own home.
mod apply;
use super::{
    ApiArchive, ApiArchiveChange, ApiDraft, ClientApiProtocol, ClientApiSettings, ClientFamily,
    ClientProfiles, DEEPSEEK_API_URL, Target,
    native::{Change, Inspection, identity, observed_phase, stopped_images},
};
use crate::{
    client_profiles::directory_identity,
    verified_path::{FileIdentity, directory_metadata, read_verified_file},
};
use anyhow::{Context, Result, ensure};
use bridge_platform::LocalDirectoryIdentity;
use bridge_storage::harness_credentials::{ApiSlot, MAX_BYTES};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use uuid::Uuid;
use zeroize::Zeroizing;

const FILE: &str = ".credentials.yaml";
const LOCK: &str = ".credentials.yaml.lock";
const CHANGED: &str = "Harness 接入已变化，请刷新列表后重新确认";

#[derive(PartialEq, Eq)]
struct Owner {
    scope: [u8; 32],
    home: LocalDirectoryIdentity,
    images: Vec<(PathBuf, FileIdentity)>,
}

impl Owner {
    fn stopped(target: &Target, profiles: &ClientProfiles) -> Result<Self> {
        let scope = target.scope(profiles)?;
        let home = directory_identity(&profiles.deepseek_home(target.entry.as_deref())?)?;

        let images = stopped_images(profiles, ClientFamily::Deepseek)?;
        ensure!(target.scope(profiles)? == scope, CHANGED);
        Ok(Self {
            scope,
            home,
            images,
        })
    }

    fn path(&self, name: &str) -> PathBuf {
        Path::new(&self.home.canonical_path).join(name)
    }

    fn load(&self) -> Result<Document> {
        let path = self.path(FILE);
        let file = identity(&path)?;
        let bytes = read_verified_file(&path, Some(&self.home), MAX_BYTES as u64, "Harness 凭据")?;
        ensure!(
            file.is_some() == bytes.is_some() && identity(&path)? == file,
            CHANGED
        );
        let bytes = Zeroizing::new(bytes.unwrap_or_default());
        let digest = self.fingerprint(file.is_some(), &bytes)?;
        Ok(Document {
            file,
            digest,
            bytes,
        })
    }

    fn fingerprint(&self, exists: bool, bytes: &[u8]) -> Result<[u8; 32]> {
        let mut hash = Sha256::new();
        hash.update(b"bridge:stopped-dsh-api:v1\0");
        hash.update(self.scope);
        hash.update(serde_json::to_vec(&(
            &self.home.canonical_path,
            &self.home.object_id,
            exists,
        ))?);
        hash.update(bytes);
        Ok(hash.finalize().into())
    }
}

struct Document {
    file: Option<FileIdentity>,
    digest: [u8; 32],
    bytes: Zeroizing<Vec<u8>>,
}

pub(super) struct Review {
    owner: Owner,
    file: Option<FileIdentity>,
    digest: [u8; 32],
}

impl Review {
    fn verify(&self, target: &Target, profiles: &ClientProfiles) -> Result<Document> {
        ensure!(Owner::stopped(target, profiles)? == self.owner, CHANGED);
        let document = self.owner.load()?;
        ensure!(
            document.file == self.file && document.digest == self.digest,
            CHANGED
        );

        Ok(document)
    }
    pub(super) fn inspect(
        target: &Target,
        profiles: &ClientProfiles,
        archive: &ApiArchive,
        pending: Option<&bridge_storage::AccountSwitchSnapshot>,
    ) -> Result<Inspection<Self>> {
        let owner = Owner::stopped(target, profiles)?;
        ensure!(
            directory_metadata(&owner.path(LOCK))?.is_none(),
            "Harness 正在写入账号"
        );
        let document = owner.load()?;
        if let Some(receipt) = pending {
            observed_phase(receipt, document.digest)?;
        }
        let slot = ApiSlot::read(&document.bytes)?;
        let ids = slot
            .key
            .as_ref()
            .map(|key| {
                archive.matching_client_ids(DEEPSEEK_API_URL, key, ClientApiProtocol::Deepseek, &[])
            })
            .unwrap_or_default();

        Ok(Inspection {
            review: Self {
                owner,
                file: document.file,
                digest: document.digest,
            },
            active: ids,
            configured: slot.key.is_some(),
        })
    }
    pub(super) fn apply(
        &self,
        target: &Target,
        profiles: &ClientProfiles,
        revision: &str,
        request: Uuid,
        change: Change,
    ) -> Result<ApiArchive> {
        let _native = apply::lock(&self.owner)?;
        match change {
            Change::Recover => apply::recover(self, target, profiles, revision, request),
            Change::Import { name } => {
                let document = self.verify(target, profiles)?;
                let api_key = ApiSlot::read(&document.bytes)?
                    .key
                    .context("当前没有可保存的 Harness API")?;
                let archive = ApiArchive::read(&profiles.directory, self.owner.scope)?;
                let id = archive
                    .matching_client_ids(
                        DEEPSEEK_API_URL,
                        &api_key,
                        ClientApiProtocol::Deepseek,
                        &[],
                    )
                    .into_iter()
                    .next();
                let change = ApiArchiveChange::SaveClientApi {
                    name,
                    draft: ApiDraft {
                        id,
                        base_url: DEEPSEEK_API_URL.into(),
                        api_key,
                    },
                    settings: ClientApiSettings {
                        protocol: ClientApiProtocol::Deepseek,
                        models: vec![],
                        library: None,
                    },
                };
                ApiArchive::update(
                    &profiles.directory,
                    self.owner.scope,
                    revision,
                    change,
                    || {
                        ensure!(Owner::stopped(target, profiles)? == self.owner, CHANGED);
                        let current = self.owner.load()?;
                        ensure!(
                            current.file == self.file && current.digest == self.digest,
                            CHANGED
                        );
                        Ok(())
                    },
                )
            }
            Change::Switch { id } => apply::switch(self, target, profiles, &id, revision, request),
        }
    }
}
