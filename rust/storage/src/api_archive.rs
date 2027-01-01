//! Desktop API archives belong to a single validated local client scope. Nothing
//! in this file is an instruction to select a provider or activate a runtime.
use crate::{
    Directory, registration_file::read_private_file, replace, saved_account::normalize_api_url,
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{collections::HashSet, path::PathBuf};
use uuid::Uuid;
use zeroize::Zeroizing;

const MAX_BYTES: usize = 16 * 1024 * 1024;
const MAX_ROWS: usize = 1000;

#[derive(Clone, Copy, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum ClientApiProtocol {
    ClaudeBearer,
    ClaudeKey,
    ClaudeCliBearer,
    ClaudeCliKey,
    Deepseek,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ClientApiSettings {
    pub protocol: ClientApiProtocol,
    pub models: Vec<String>,
    // A Desktop library selection is private, never part of an editable DTO.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub library: Option<ClaudeLibraryEntry>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ClaudeLibraryEntry {
    pub id: Uuid,
    pub imported_digest: Option<[u8; 32]>,
}

pub const DEEPSEEK_API_URL: &str = "https://api.deepseek.com";

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Record {
    id: String,
    name: String,
    base_url: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    client: Option<ClientApiSettings>,
    key: Zeroizing<String>,
}

// Only the four settings owned by the CLI selector belong here. OAuth files
// remain under Claude's control. Native rows never enter the API probe path.
#[cfg(windows)]
#[derive(Clone, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ClaudeCliEnvironment {
    pub base_url: Option<String>,
    pub api_key: Option<Zeroizing<String>>,
    pub auth_token: Option<Zeroizing<String>>,
    pub model: Option<String>,
}

#[cfg(windows)]
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ClaudeCliNative {
    pub id: String,
    pub name: String,
    pub environment: ClaudeCliEnvironment,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Store {
    version: u8,
    scope: String,
    generation: Uuid,
    accounts: Vec<Record>,
    #[cfg(windows)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    claude_cli_native: Option<ClaudeCliNative>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedApiRow {
    pub id: String,
    pub name: String,
    pub base_url: String,
    pub model: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub client: Option<ClientApiSettings>,
}

#[derive(Deserialize)]
#[serde(
    tag = "action",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum ApiArchiveChange {
    #[cfg(windows)]
    #[serde(skip)]
    SaveClaudeCliNative {
        name: String,
        environment: ClaudeCliEnvironment,
    },
    // Only the provider-specific desktop handler can construct this variant.
    #[serde(skip)]
    SaveClientApi {
        name: String,
        draft: ApiDraft,
        settings: ClientApiSettings,
    },
    AddApi {
        id: Option<String>,
        name: String,
        base_url: String,
        api_key: Zeroizing<String>,
        model: String,
    },
    Rename {
        id: String,
        name: String,
    },
    Delete {
        id: String,
    },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct ApiDraft {
    pub id: Option<String>,
    pub base_url: String,
    pub api_key: Zeroizing<String>,
}

pub struct ApiConnection {
    pub base_url: String,
    pub key: Zeroizing<String>,
}

impl ApiConnection {
    pub fn new(base_url: &str, key: Zeroizing<String>) -> Result<Self> {
        check_key(&key)?;
        Ok(Self {
            base_url: check_url(base_url)?,
            key,
        })
    }
}

pub struct ApiArchive {
    path: PathBuf,
    store: Store,
    revision: String,
}

fn is_format_char(value: char) -> bool {
    matches!(
        value as u32,
        0x00ad
            | 0x0600..=0x0605
            | 0x061c
            | 0x06dd
            | 0x070f
            | 0x0890..=0x0891
            | 0x08e2
            | 0x180e
            | 0x200b..=0x200f
            | 0x202a..=0x202e
            | 0x2060..=0x2064
            | 0x2066..=0x206f
            | 0xfeff
            | 0xfff9..=0xfffb
            | 0x110bd
            | 0x110cd
            | 0x13430..=0x1343f
            | 0x1bca0..=0x1bca3
            | 0x1d173..=0x1d17a
            | 0xe0001
            | 0xe0020..=0xe007f
    )
}

fn check_name(name: &str, max_length: usize) -> Result<()> {
    ensure!(
        !name.trim().is_empty()
            && name.chars().count() <= max_length
            && !name.chars().any(|c| c.is_control() || is_format_char(c)),
        "请填写有效名称"
    );
    Ok(())
}

fn check_key(key: &str) -> Result<()> {
    ensure!(
        !key.is_empty() && key.len() <= 8192 && key.bytes().all(|b| (0x21..=0x7e).contains(&b)),
        "请填写有效 API Key"
    );
    Ok(())
}

fn check_url(url: &str) -> Result<String> {
    ensure!(
        url.starts_with("https://") || url.starts_with("http://"),
        "请填写完整的 API 地址"
    );
    let normalized = normalize_api_url(url)?;
    ensure!(normalized.len() <= 2000, "API 地址过长");
    Ok(normalized)
}

impl Store {
    fn validate(&self, scope: &str) -> Result<()> {
        ensure!(
            self.version == 1 && self.scope == scope && self.accounts.len() <= MAX_ROWS,
            "本机 API 档案与当前配置不匹配"
        );
        let mut ids = HashSet::new();
        #[cfg(windows)]
        if let Some(native) = &self.claude_cli_native {
            ensure!(
                Uuid::parse_str(&native.id)
                    .is_ok_and(|id| !id.is_nil() && id.simple().to_string() == native.id),
                "Claude Code 原生档案标识无效"
            );
            check_name(&native.name, 80)?;
            ids.insert(&native.id);
        }
        for row in &self.accounts {
            ensure!(
                row.id.len() == 32
                    && row
                        .id
                        .bytes()
                        .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
                    && ids.insert(&row.id),
                "API 档案标识无效"
            );
            let name_limit = match row.client.as_ref().map(|client| client.protocol) {
                Some(ClientApiProtocol::Deepseek) => 100,
                Some(ClientApiProtocol::ClaudeCliBearer | ClientApiProtocol::ClaudeCliKey) => 80,
                Some(_) => 120,
                None => 80,
            };
            check_name(&row.name, name_limit)?;
            check_key(&row.key)?;
            ensure!(check_url(&row.base_url)? == row.base_url, "API 地址无效");
            let models = if let Some(client) = &row.client {
                ensure!(row.model.is_empty(), "客户端档案格式无效");
                if client.protocol == ClientApiProtocol::Deepseek {
                    ensure!(
                        row.base_url == DEEPSEEK_API_URL
                            && client.models.is_empty()
                            && client.library.is_none(),
                        "DeepSeek 官方 API 配置无效"
                    );
                    continue;
                }
                if matches!(
                    client.protocol,
                    ClientApiProtocol::ClaudeCliKey | ClientApiProtocol::ClaudeCliBearer
                ) {
                    ensure!(
                        client.library.is_none() && client.models.len() <= 1,
                        "Claude CLI 配置无效"
                    );
                } else {
                    ensure!(
                        client
                            .library
                            .as_ref()
                            .is_none_or(|entry| !entry.id.is_nil()),
                        "Claude 配置标识无效"
                    );
                    ensure!(
                        (1..=200).contains(&client.models.len()),
                        "请填写 1 到 200 个模型 ID"
                    );
                }
                client.models.as_slice()
            } else {
                std::slice::from_ref(&row.model)
            };
            ensure!(
                models.iter().all(|model| {
                    (1..=200).contains(&model.chars().count())
                        && !model
                            .chars()
                            .any(|c| c.is_whitespace() || c.is_control() || is_format_char(c))
                }),
                "请填写有效模型 ID"
            );
        }
        Ok(())
    }
}

fn check_directory(directory: &Directory) -> Result<()> {
    let metadata = std::fs::symlink_metadata(directory.root())?;
    ensure!(
        metadata.is_dir() && !metadata.is_symlink(),
        "拒绝链接或非普通 API 档案目录"
    );
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        ensure!(
            metadata.file_attributes() & 0x0000_0400 == 0,
            "拒绝重解析 API 档案目录"
        );
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        ensure!(
            metadata.uid() == unsafe { libc::geteuid() } && metadata.mode() & 0o077 == 0,
            "API 档案目录必须仅对当前用户开放"
        );
    }
    Ok(())
}

impl ApiArchive {
    pub fn read(directory: &Directory, scope: [u8; 32]) -> Result<Self> {
        check_directory(directory)?;
        let scope = hex::encode(scope);
        let path = directory.root().join(format!("codex-api-{scope}.bin"));
        let data = read_private_file(&path, (MAX_BYTES + 4096) as u64)?.map(Zeroizing::new);
        let mut revision = Sha256::new();
        revision.update(scope.as_bytes());
        let store = if let Some(bytes) = data {
            revision.update(bytes.as_slice());
            #[cfg(windows)]
            let bytes = crate::zcode_login_dpapi::unprotect_private_data(
                &bytes,
                scope.as_bytes(),
                MAX_BYTES,
            )
            .context("无法解锁此 Windows 用户的 API 档案")?;
            ensure!(bytes.len() <= MAX_BYTES, "API 档案过大");
            let store: Store = serde_json::from_slice(&bytes)
                .map_err(|_| anyhow::anyhow!("本机 API 档案格式无效"))?;
            store.validate(&scope)?;
            store
        } else {
            Store {
                version: 1,
                scope,
                generation: Uuid::nil(),
                accounts: Vec::new(),
                #[cfg(windows)]
                claude_cli_native: None,
            }
        };
        Ok(Self {
            path,
            store,
            revision: hex::encode(revision.finalize()),
        })
    }

    pub fn revision(&self) -> &str {
        &self.revision
    }

    #[cfg(windows)]
    pub fn claude_cli_native(&self) -> Option<&ClaudeCliNative> {
        self.store.claude_cli_native.as_ref()
    }

    pub fn contains_codex_api(&self, connection: &ApiConnection, model: &str) -> bool {
        self.store.accounts.iter().any(|row| {
            row.client.is_none()
                && row.base_url == connection.base_url
                && row.model == model
                && row.key == connection.key
        })
    }

    pub fn require_revision(&self, expected: &str) -> Result<()> {
        ensure!(self.revision == expected, "API 档案已变化，请刷新后再操作");
        Ok(())
    }

    pub fn into_rows(self) -> Vec<SavedApiRow> {
        self.store
            .accounts
            .into_iter()
            .map(|row| SavedApiRow {
                id: row.id,
                name: row.name,
                base_url: row.base_url,
                model: row.model,
                client: row.client.map(|mut client| {
                    client.library = None;
                    client
                }),
            })
            .collect()
    }

    fn position(&self, id: &str) -> Result<usize> {
        self.store
            .accounts
            .iter()
            .position(|row| row.id == id)
            .context("找不到当前配置的 API 档案")
    }

    pub fn saved_connection(&self, id: &str) -> Result<ApiConnection> {
        let row = &self.store.accounts[self.position(id)?];
        ensure!(row.client.is_none(), "API 档案类型不匹配");
        Ok(ApiConnection {
            base_url: row.base_url.clone(),
            key: row.key.clone(),
        })
    }

    #[cfg(windows)]
    pub fn codex_model(&self, id: &str) -> Result<&str> {
        let row = &self.store.accounts[self.position(id)?];
        ensure!(row.client.is_none(), "API 档案类型不匹配");
        Ok(&row.model)
    }

    pub fn saved_client_api(&self, id: &str) -> Result<(String, ApiConnection, ClientApiSettings)> {
        let row = &self.store.accounts[self.position(id)?];
        let settings = row.client.as_ref().context("客户端 API 档案类型不匹配")?;
        let connection = ApiConnection::new(&row.base_url, row.key.clone())?;
        Ok((row.name.clone(), connection, settings.clone()))
    }

    pub fn matching_client_ids(
        &self,
        base_url: &str,
        key: &str,
        protocol: ClientApiProtocol,
        models: &[String],
    ) -> Vec<String> {
        use subtle::ConstantTimeEq;
        self.store
            .accounts
            .iter()
            .filter(|row| {
                row.base_url == base_url
                    && row.client.as_ref().is_some_and(|client| {
                        client.protocol == protocol && client.models == models
                    })
                    && bool::from(row.key.as_bytes().ct_eq(key.as_bytes()))
            })
            .map(|row| row.id.clone())
            .collect()
    }

    pub fn draft_connection(&self, draft: ApiDraft) -> Result<ApiConnection> {
        self.resolve_connection(draft, None)
    }

    pub fn client_connection(
        &self,
        draft: ApiDraft,
        protocol: ClientApiProtocol,
    ) -> Result<ApiConnection> {
        self.resolve_connection(draft, Some(protocol))
    }

    fn resolve_connection(
        &self,
        draft: ApiDraft,
        protocol: Option<ClientApiProtocol>,
    ) -> Result<ApiConnection> {
        let base_url = check_url(&draft.base_url)?;
        if protocol == Some(ClientApiProtocol::Deepseek) {
            ensure!(
                base_url == DEEPSEEK_API_URL,
                "仅支持 DeepSeek 官方 API 地址"
            );
        }
        if let Some(id) = draft.id {
            ensure!(
                id.len() == 32
                    && id
                        .bytes()
                        .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()),
                "API 档案标识无效"
            );
            let row = &self.store.accounts[self.position(&id)?];
            if draft.api_key.is_empty() {
                ensure!(
                    row.base_url == base_url
                        && row.client.as_ref().map(|client| client.protocol) == protocol,
                    "API 地址或认证方式已变化，请重新填写 API Key"
                );
                return Ok(ApiConnection {
                    base_url,
                    key: row.key.clone(),
                });
            }
        }
        ApiConnection::new(&base_url, draft.api_key)
    }

    fn save_api(
        &mut self,
        name: String,
        draft: ApiDraft,
        model: String,
        client: Option<ClientApiSettings>,
    ) -> Result<()> {
        let id = draft.id.clone();
        let connection =
            self.resolve_connection(draft, client.as_ref().map(|settings| settings.protocol))?;
        let position = id.as_deref().map(|id| self.position(id)).transpose()?;
        let row = Record {
            id: id.unwrap_or_else(|| Uuid::new_v4().simple().to_string()),
            name: name.trim().to_owned(),
            model,
            client,
            base_url: connection.base_url,
            key: connection.key,
        };
        if let Some(position) = position {
            self.store.accounts[position] = row;
        } else {
            self.store.accounts.push(row);
        }
        Ok(())
    }

    fn change(&mut self, change: ApiArchiveChange) -> Result<()> {
        match change {
            #[cfg(windows)]
            ApiArchiveChange::SaveClaudeCliNative { name, environment } => {
                let id = self
                    .store
                    .claude_cli_native
                    .take()
                    .map(|row| row.id)
                    .unwrap_or_else(|| Uuid::new_v4().simple().to_string());
                self.store.claude_cli_native = Some(ClaudeCliNative {
                    id,
                    name: name.trim().into(),
                    environment,
                });
            }
            ApiArchiveChange::AddApi {
                id,
                name,
                base_url,
                api_key,
                model,
            } => {
                self.save_api(
                    name,
                    ApiDraft {
                        id,
                        base_url,
                        api_key,
                    },
                    model,
                    None,
                )?;
            }
            ApiArchiveChange::SaveClientApi {
                name,
                draft,
                mut settings,
            } => {
                if matches!(
                    settings.protocol,
                    ClientApiProtocol::ClaudeKey | ClientApiProtocol::ClaudeBearer
                ) && settings.library.is_none()
                {
                    // A draft edit creates a new library entry when applied. Never
                    // overwrite a previously imported or externally changed file.
                    settings.library = Some(ClaudeLibraryEntry {
                        id: Uuid::new_v4(),
                        imported_digest: None,
                    });
                }
                self.save_api(name, draft, String::new(), Some(settings))?;
            }
            #[cfg(windows)]
            ApiArchiveChange::Rename { id, name }
                if self.claude_cli_native().is_some_and(|row| row.id == id) =>
            {
                self.store.claude_cli_native.as_mut().unwrap().name = name.trim().to_owned();
            }
            #[cfg(windows)]
            ApiArchiveChange::Delete { id }
                if self.claude_cli_native().is_some_and(|row| row.id == id) =>
            {
                self.store.claude_cli_native = None;
            }
            ApiArchiveChange::Rename { id, name } => {
                let position = self.position(&id)?;
                self.store.accounts[position].name = name.trim().to_owned();
            }
            ApiArchiveChange::Delete { id } => {
                let position = self.position(&id)?;
                self.store.accounts.remove(position);
            }
        }
        // Even a return to the empty set must invalidate outstanding forms.
        self.store.generation = Uuid::new_v4();
        self.store.validate(&self.store.scope)
    }

    pub fn update(
        directory: &Directory,
        scope: [u8; 32],
        expected: &str,
        change: ApiArchiveChange,
        mut verify_target: impl FnMut() -> Result<()>,
    ) -> Result<Self> {
        check_directory(directory)?;
        let _lock = directory.lock()?;
        let mut archive = Self::read(directory, scope)?;
        archive.require_revision(expected)?;
        archive.change(change)?;
        let bytes = Zeroizing::new(serde_json::to_vec(&archive.store)?);
        ensure!(bytes.len() <= MAX_BYTES, "API 档案过大");
        #[cfg(windows)]
        let bytes = crate::zcode_login_dpapi::protect_private_data(
            &bytes,
            archive.store.scope.as_bytes(),
            MAX_BYTES,
        )?;
        verify_target()?;
        Self::read(directory, scope)?.require_revision(expected)?;
        replace(&archive.path, &bytes)?;
        let mut digest = Sha256::new();
        digest.update(archive.store.scope.as_bytes());
        digest.update(bytes.as_slice());
        let committed_revision = hex::encode(digest.finalize());
        // A failed postcondition is an unknown outcome, never a rollback or replay.
        verify_target()?;
        let persisted = Self::read(directory, scope)?;
        persisted.require_revision(&committed_revision)?;
        Ok(persisted)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scope(seed: u8) -> [u8; 32] {
        [seed; 32]
    }

    #[test]
    fn crud_reopen_scope_isolation_and_revision_cas() -> Result<()> {
        let root = tempfile::tempdir()?;
        let directory = Directory::open(root.path().join("profile"))?;
        let target_a = scope(1);
        let target_b = scope(2);

        let initial = ApiArchive::read(&directory, target_a)?;
        assert!(initial.revision().len() == 64);
        let rev0 = initial.revision().to_owned();
        assert!(initial.into_rows().is_empty());

        let added = ApiArchive::update(
            &directory,
            target_a,
            &rev0,
            ApiArchiveChange::AddApi {
                id: None,
                name: "  Primary API  ".into(),
                base_url: "https://api.example.test/v1/".into(),
                api_key: Zeroizing::new("secret-key-one".into()),
                model: "route/model-a".into(),
            },
            || Ok(()),
        )?;
        let rev1 = added.revision().to_owned();
        assert_ne!(rev1, rev0);
        let rows = added.into_rows();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].name, "Primary API");
        assert_eq!(rows[0].base_url, "https://api.example.test/v1");
        assert_eq!(rows[0].model, "route/model-a");
        let saved_id = rows[0].id.clone();

        // Stale revision fails closed without mutating the file.
        assert!(
            ApiArchive::update(
                &directory,
                target_a,
                &rev0,
                ApiArchiveChange::Rename {
                    id: saved_id.clone(),
                    name: "Stale".into(),
                },
                || Ok(()),
            )
            .is_err()
        );

        // Separate scope is completely isolated.
        let other = ApiArchive::read(&directory, target_b)?;
        assert!(other.into_rows().is_empty());

        // Reopen preserves saved connection and enforces key re-entry on URL change.
        let reopened = ApiArchive::read(&directory, target_a)?;
        assert_eq!(reopened.revision(), rev1);
        let same_url = reopened.draft_connection(ApiDraft {
            id: Some(saved_id.clone()),
            base_url: "https://api.example.test/v1/".into(),
            api_key: Zeroizing::new(String::new()),
        })?;
        assert_eq!(same_url.key.as_str(), "secret-key-one");
        assert!(
            reopened
                .draft_connection(ApiDraft {
                    id: Some(saved_id.clone()),
                    base_url: "https://other.example.test/v1".into(),
                    api_key: Zeroizing::new(String::new()),
                })
                .is_err()
        );

        // Edit without replacing key when base_url is unchanged.
        let edited = ApiArchive::update(
            &directory,
            target_a,
            &rev1,
            ApiArchiveChange::AddApi {
                id: Some(saved_id.clone()),
                name: "Edited API".into(),
                base_url: "https://api.example.test/v1".into(),
                api_key: Zeroizing::new(String::new()),
                model: "route/model-b".into(),
            },
            || Ok(()),
        )?;
        let rev2 = edited.revision().to_owned();
        assert_eq!(
            edited.saved_connection(&saved_id)?.key.as_str(),
            "secret-key-one"
        );

        // Rename and delete advance revision even when returning to empty.
        let renamed = ApiArchive::update(
            &directory,
            target_a,
            &rev2,
            ApiArchiveChange::Rename {
                id: saved_id.clone(),
                name: "Renamed API".into(),
            },
            || Ok(()),
        )?;
        let rev3 = renamed.revision().to_owned();
        assert_eq!(renamed.into_rows()[0].name, "Renamed API");

        let deleted = ApiArchive::update(
            &directory,
            target_a,
            &rev3,
            ApiArchiveChange::Delete {
                id: saved_id.clone(),
            },
            || Ok(()),
        )?;
        let rev4 = deleted.revision().to_owned();
        assert_ne!(rev4, rev0);
        assert_ne!(rev4, rev3);
        assert!(deleted.into_rows().is_empty());

        let file_path = directory
            .root()
            .join(format!("codex-api-{}.bin", hex::encode(target_a)));
        let disk_bytes = std::fs::read(&file_path)?;
        #[cfg(windows)]
        assert!(
            !disk_bytes
                .windows("secret-key-one".len())
                .any(|w| w == b"secret-key-one")
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::symlink_metadata(&file_path)?.permissions().mode();
            assert_eq!(mode & 0o077, 0);
        }
        let _ = disk_bytes;
        Ok(())
    }

    #[test]
    fn rejects_symlink_and_scope_tampering() -> Result<()> {
        let root = tempfile::tempdir()?;
        let directory = Directory::open(root.path().join("profile"))?;
        let target_a = scope(3);
        let target_b = scope(4);
        let rev = ApiArchive::read(&directory, target_a)?
            .revision()
            .to_owned();
        ApiArchive::update(
            &directory,
            target_a,
            &rev,
            ApiArchiveChange::AddApi {
                id: None,
                name: "Scoped".into(),
                base_url: "https://api.example.test/v1".into(),
                api_key: Zeroizing::new("secret-scoped".into()),
                model: "gpt-test".into(),
            },
            || Ok(()),
        )?;
        let path_a = directory
            .root()
            .join(format!("codex-api-{}.bin", hex::encode(target_a)));
        let path_b = directory
            .root()
            .join(format!("codex-api-{}.bin", hex::encode(target_b)));
        std::fs::copy(&path_a, &path_b)?;
        assert!(ApiArchive::read(&directory, target_b).is_err());
        std::fs::remove_file(&path_b)?;

        let outside = root.path().join("outside.bin");
        std::fs::copy(&path_a, &outside)?;
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&outside, &path_b)?;
            assert!(ApiArchive::read(&directory, target_b).is_err());
        }
        #[cfg(windows)]
        if std::os::windows::fs::symlink_file(&outside, &path_b).is_ok() {
            assert!(ApiArchive::read(&directory, target_b).is_err());
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "api_archive_tests.rs"]
mod regression_tests;
