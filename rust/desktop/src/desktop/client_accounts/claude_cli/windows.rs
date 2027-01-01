//! The local CLI uses its own native settings. A Desktop library entry, an old
//! index or a browser-supplied directory cannot select an account here.
mod transaction;

use super::super::native::{self, Change, Document, UNKNOWN, identity, set_field};
use super::{
    ApiArchive, ApiArchiveChange, ClaudeCliStore, ClientApiProtocol, Console, directory_identity,
    scope,
};
use crate::verified_path::FileIdentity;
use anyhow::{Result, bail, ensure};
use bridge_platform::LocalDirectoryIdentity;
use bridge_providers::ClaudeRuntimeStatus;
use bridge_storage::{
    AccountSwitchSnapshot, ClaudeCliEnvironment as Environment, Directory, unique_json_object,
};
use serde_json::{Value, json, value::RawValue};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};
use tokio::task::spawn_blocking;
use zeroize::Zeroizing;

const CHANGED: &str = "Claude Code 接入已变化，请刷新后重新确认";
const AMBIGUOUS: &str = "Claude Code 设置无法安全合并";
const FILE: &str = "settings.json";
const LIMIT: u64 = 2 * 1024 * 1024;
const FIELDS: [&str; 4] = [
    "ANTHROPIC_BASE_URL",
    "ANTHROPIC_API_KEY",
    "ANTHROPIC_AUTH_TOKEN",
    "ANTHROPIC_MODEL",
];

struct Settings {
    document: Document,
    env: Environment,
}

impl Settings {
    fn read(home: &Path) -> Result<Self> {
        let document = Document::read(&home.join(FILE), LIMIT)?;
        let root = unique_json_object(document.text()?)?;
        ensure!(!root.contains_key("apiKeyHelper"), AMBIGUOUS);
        let fields = unique_json_object(root.get("env").map_or("{}", |value| value.get()))?;
        for name in fields.keys() {
            let upper = name.to_ascii_uppercase();
            if upper.starts_with("ANTHROPIC_")
                || upper.starts_with("CLAUDE_CODE_USE_")
                || matches!(
                    upper.as_str(),
                    "CLAUDE_CODE_OAUTH_TOKEN" | "CLAUDE_CODE_PROVIDER_MANAGED_BY_HOST"
                )
            {
                ensure!(FIELDS.contains(&name.as_str()), AMBIGUOUS);
            }
        }
        let field = |name: &str| -> Result<Option<String>> {
            let Some(raw) = fields.get(name) else {
                return Ok(None);
            };
            let value: String = serde_json::from_str(raw.get())?;
            ensure!(
                value.len() <= 8192 && !value.chars().any(char::is_control),
                AMBIGUOUS
            );
            Ok(Some(value))
        };
        let env = Environment {
            base_url: field(FIELDS[0])?,
            api_key: field(FIELDS[1])?.map(Zeroizing::new),
            auth_token: field(FIELDS[2])?.map(Zeroizing::new),
            model: field(FIELDS[3])?,
        };
        ensure!(env.api_key.is_none() || env.auth_token.is_none(), AMBIGUOUS);
        Ok(Self { document, env })
    }

    fn merged(&self, selected: &Environment) -> Result<Zeroizing<Vec<u8>>> {
        let text = self.document.text()?;
        let root = unique_json_object(text)?;
        let fields = unique_json_object(root.get("env").map_or("{}", |value| value.get()))?;
        let mut env: BTreeMap<_, Box<RawValue>> = fields
            .into_iter()
            .filter(|(key, _)| !FIELDS.contains(&key.as_str()))
            .map(|(key, raw)| (key, raw.to_owned()))
            .collect();
        let values = [
            selected.base_url.as_ref(),
            selected.api_key.as_deref(),
            selected.auth_token.as_deref(),
            selected.model.as_ref(),
        ];
        for (key, value) in FIELDS.into_iter().zip(values) {
            if let Some(value) = value {
                env.insert(key.into(), serde_json::value::to_raw_value(value)?);
            }
        }
        let mut next = set_field(text, "env", &serde_json::to_string(&env)?)?;
        if self.document.bytes.starts_with(&[0xef, 0xbb, 0xbf]) {
            next.insert(0, '\u{feff}');
        }
        ensure!(next.len() <= LIMIT as usize, AMBIGUOUS);
        Ok(Zeroizing::new(next.into_bytes()))
    }

    fn active(&self, archive: &ApiArchive) -> Vec<String> {
        let mut ids = if let Some(url) = &self.env.base_url
            && let Some(secret) = self.env.api_key.as_ref().or(self.env.auth_token.as_ref())
        {
            let protocol = if self.env.api_key.is_some() {
                ClientApiProtocol::ClaudeCliKey
            } else {
                ClientApiProtocol::ClaudeCliBearer
            };
            archive.matching_client_ids(url, secret, protocol, self.env.model.as_slice())
        } else {
            Vec::new()
        };
        if let Some(native) = archive.claude_cli_native()
            && native.environment == self.env
        {
            ids.insert(0, native.id.clone());
        }
        ids
    }
}

fn selection(archive: &ApiArchive, id: &str) -> Result<(Environment, Option<&'static str>)> {
    if let Some(native) = archive.claude_cli_native()
        && native.id == id
    {
        return Ok((native.environment.clone(), None));
    }
    let (_, connection, settings) = archive.saved_client_api(id)?;
    let mut env = Environment {
        base_url: Some(connection.base_url),
        model: settings.models.into_iter().next(),
        ..Default::default()
    };
    let method = match settings.protocol {
        ClientApiProtocol::ClaudeCliKey => {
            env.api_key = Some(connection.key);
            "api_key"
        }
        ClientApiProtocol::ClaudeCliBearer => {
            env.auth_token = Some(connection.key);
            "oauth_token"
        }
        _ => bail!(CHANGED),
    };
    Ok((env, Some(method)))
}

#[derive(PartialEq, Eq)]
struct Owner {
    home: LocalDirectoryIdentity,
    scope: [u8; 32],
    executable: PathBuf,
    image: FileIdentity,
    credentials: Option<FileIdentity>,
}

impl Owner {
    fn capture(home: &Path) -> Result<Self> {
        let store = ClaudeCliStore::from_environment();
        ensure!(store.profile_dir() == home, CHANGED);
        let (executable, image) = store.account_executable()?;
        Ok(Self {
            home: directory_identity(home)?,
            scope: scope(home)?,
            executable,
            image,
            credentials: identity(&home.join(".credentials.json"))?,
        })
    }

    fn fingerprint(&self, revision: &str, settings: Option<[u8; 32]>) -> Result<[u8; 32]> {
        Ok(Sha256::digest(serde_json::to_vec(&(
            "claude-code-settings-v1",
            self.scope,
            &self.executable,
            self.image,
            self.credentials,
            revision,
            settings,
        ))?)
        .into())
    }
}

pub(in crate::desktop::client_accounts) struct Review {
    owner: Owner,
    file: Option<FileIdentity>,
    digest: Option<[u8; 32]>,
}

impl Review {
    fn read(home: &Path, key: [u8; 32]) -> Result<(Self, Settings)> {
        let owner = Owner::capture(home)?;
        let settings = Settings::read(home)?;
        ensure!(
            owner.scope == key && Owner::capture(home)? == owner,
            CHANGED
        );
        let review = Self {
            owner,
            file: settings.document.file,
            digest: settings.document.digest(),
        };
        Ok((review, settings))
    }

    pub(in crate::desktop::client_accounts) fn inspect(
        home: &Path,
        key: [u8; 32],
        archive: &ApiArchive,
        pending: Option<&AccountSwitchSnapshot>,
        data: &mut Value,
    ) -> Result<Self> {
        let (review, settings) = Self::read(home, key)?;
        let active = settings.active(archive);
        if let Some(receipt) = pending {
            let state = review
                .owner
                .fingerprint(archive.revision(), review.digest)?;
            ensure!(
                state == receipt.source_fingerprint() || state == receipt.target_fingerprint(),
                UNKNOWN
            );
            data["canRecover"] = json!(true);
        } else {
            data["canImport"] = json!(
                active.is_empty()
                    || archive
                        .claude_cli_native()
                        .is_some_and(|n| n.environment == settings.env)
            );
            data["canSwitch"] = json!(true);
        }
        data["activeId"] = json!(active.first());
        data["activeIds"] = json!(active);
        Ok(review)
    }

    fn verify(&self, home: &Path) -> Result<Settings> {
        ensure!(Owner::capture(home)? == self.owner, CHANGED);
        let settings = Settings::read(home)?;
        ensure!(
            settings.document.file == self.file && settings.document.digest() == self.digest,
            CHANGED
        );
        Ok(settings)
    }
}

// Bind the optional CLI target to the Desktop review, without retaining secrets
// or granting the renderer a second, independently usable ticket.
pub(in crate::desktop::client_accounts) struct SyncTarget {
    home: PathBuf,
    review: Review,
    revision: String,
}

impl SyncTarget {
    pub(in crate::desktop::client_accounts) fn inspect(directory: &Directory) -> Result<Self> {
        let home = ClaudeCliStore::from_environment().profile_dir().to_owned();
        let key = scope(&home)?;
        let archive = ApiArchive::read(directory, key)?;
        let (review, _) = Review::read(&home, key)?;
        Ok(Self {
            home,
            review,
            revision: archive.revision().to_owned(),
        })
    }

    pub(in crate::desktop::client_accounts) fn verify(&self, directory: &Directory) -> Result<()> {
        let archive = ApiArchive::read(directory, self.review.owner.scope)?;
        archive.require_revision(&self.revision)?;
        self.review.verify(&self.home)?;
        Ok(())
    }

    pub(in crate::desktop::client_accounts) fn require_idle(
        &self,
        directory: &Directory,
    ) -> Result<()> {
        self.verify(directory)?;
        ClaudeCliStore::from_environment().verify_account_idle(&self.review.owner.executable)
    }
}

pub(super) fn protect_active(
    home: &Path,
    directory: &Directory,
    change: &ApiArchiveChange,
) -> Result<()> {
    let id = match change {
        ApiArchiveChange::SaveClientApi { draft, .. } => draft.id.as_deref(),
        ApiArchiveChange::Delete { id } => Some(id.as_str()),
        _ => None,
    };
    if let Some(id) = id {
        let archive = ApiArchive::read(directory, scope(home)?)?;
        let settings = Settings::read(home)?;
        ensure!(
            !settings.active(&archive).iter().any(|active| active == id),
            "请先切换到其他接入"
        );
    }
    Ok(())
}

impl Console {
    pub(in crate::desktop::client_accounts) async fn release_idle_claude(&self) -> Result<()> {
        let mut sessions = self.claude_live_sessions.write().await;
        for owner in sessions.values() {
            let runtime = owner.runtime.lock().await;
            ensure!(
                matches!(
                    runtime.status(),
                    ClaudeRuntimeStatus::Idle
                        | ClaudeRuntimeStatus::Exited
                        | ClaudeRuntimeStatus::Interrupted
                ),
                "请先结束已继续的本机 Claude Code 会话再切换接入"
            );
        }
        for owner in sessions.values() {
            let mut runtime = owner.runtime.lock().await;
            if runtime.status() != ClaudeRuntimeStatus::Exited {
                runtime.close().await?;
            }
        }
        sessions.clear();
        Ok(())
    }

    pub(super) async fn change_cli_selection(
        &self,
        home: PathBuf,
        revision: String,
        action: native::Action,
    ) -> Result<ApiArchive> {
        let write = self.acquire_write_gate().await;
        let directory = self.directory.clone();
        let reviews = self.native_accounts.clone();
        let (review, request, change) = spawn_blocking({
            let home = home.clone();
            let revision = revision.clone();
            let directory = directory.clone();
            move || -> Result<_> {
                let key = scope(&home)?;
                let archive = ApiArchive::read(&directory, key)?;
                archive.require_revision(&revision)?;
                let (review, request, change) = reviews.take_cli(key, &revision, action)?;
                let current = review.verify(&home)?;
                if let Change::Switch { id } = &change {
                    ensure!(current.env != selection(&archive, id)?.0, CHANGED);
                }
                Ok((review, request, change))
            }
        })
        .await??;
        if !matches!(change, Change::Import { .. }) {
            self.release_idle_claude().await?;
        }
        spawn_blocking(move || {
            let _write = write;
            transaction::apply(review, &home, &directory, &revision, request, change)
        })
        .await?
    }
}
