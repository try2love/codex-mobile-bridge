use super::{CHANGED, Document, FileIdentity, Staged, identity};
use anyhow::{Context, Result, ensure};
use bridge_codex::accounts::NativeAccountConfig;
use bridge_storage::{ApiConnection, unique_json_object};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::Path;
use zeroize::Zeroizing;

pub(super) const CONFIG: usize = 0;
pub(super) const AUTH: usize = 1;
const NAMES: [&str; 2] = ["config.toml", "auth.json"];
const LIMIT: usize = 1024 * 1024;
const UNSUPPORTED: &str = "请先在 Codex 中核对原生登录、配置组和接入管理方式";

pub(super) type Hashes = [Option<[u8; 32]>; 2];

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Image([Option<Zeroizing<Vec<u8>>>; 2]);

#[derive(PartialEq, Eq)]
pub(super) struct Stamp {
    files: [Option<FileIdentity>; 2],
    pub hashes: Hashes,
}

pub(super) struct Snapshot {
    pub image: Image,
    pub stamp: Stamp,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ApiAuth {
    auth_mode: String,
    #[serde(rename = "OPENAI_API_KEY")]
    key: Zeroizing<String>,
}

pub(super) enum Login {
    ApiKey(Zeroizing<String>),
    ChatGpt(Zeroizing<String>),
    SignedOut,
}

impl Login {
    pub fn expected(&self) -> bridge_codex::accounts::LiveLogin<'_> {
        use bridge_codex::accounts::LiveLogin;
        match self {
            Self::ApiKey(key) => LiveLogin::ApiKey(key),
            Self::ChatGpt(access) => LiveLogin::ChatGpt(access),
            Self::SignedOut => LiveLogin::SignedOut,
        }
    }
}

pub(super) fn fingerprint(scope: [u8; 32], hashes: Hashes) -> Result<[u8; 32]> {
    Ok(Sha256::digest(serde_json::to_vec(&("codex-files-v1", scope, hashes))?).into())
}

fn digest(data: &[u8]) -> [u8; 32] {
    Sha256::digest(data).into()
}

pub(super) fn cleared() -> Option<[u8; 32]> {
    Some(digest(b"{}"))
}

impl Snapshot {
    pub fn read(home: &Path) -> Result<Self> {
        let mut files = [None; 2];
        let mut image = Image([None, None]);
        for (index, name) in NAMES.iter().enumerate() {
            let document = Document::read(&home.join(name), LIMIT as u64)?;
            files[index] = document.file;
            if document.file.is_some() {
                image.0[index] = Some(document.bytes);
            }
        }
        for (index, name) in NAMES.iter().enumerate() {
            ensure!(identity(&home.join(name))? == files[index], CHANGED);
        }
        let stamp = Stamp {
            files,
            hashes: image.hashes(),
        };
        Ok(Self { image, stamp })
    }

    pub fn install(
        &self,
        home: &Path,
        index: usize,
        data: Option<&[u8]>,
        check: impl FnOnce() -> Result<()>,
    ) -> Result<Stamp> {
        let staged = data.map(|bytes| Staged::new(home, bytes)).transpose()?;
        let path = home.join(NAMES[index]);
        check()?;
        ensure!(Self::read(home)?.stamp == self.stamp, CHANGED);
        if let Some(file) = staged {
            file.install(&path, self.stamp.files[index].is_some())?;
        } else {
            std::fs::remove_file(path)?;
        }
        let observed = Self::read(home)?.stamp;
        let mut expected = self.stamp.hashes;
        expected[index] = data.map(digest);
        ensure!(
            observed.hashes == expected && observed.files[1 - index] == self.stamp.files[1 - index],
            CHANGED
        );
        Ok(observed)
    }
}

impl Image {
    pub fn get(&self, index: usize) -> Option<&[u8]> {
        self.0[index].as_ref().map(|bytes| bytes.as_slice())
    }

    pub fn hashes(&self) -> Hashes {
        [self.get(CONFIG).map(digest), self.get(AUTH).map(digest)]
    }

    // Only an original file-backed OpenAI profile can become the baseline.
    // Subsequent API selections always derive from that same image.
    pub fn native(&self) -> Result<NativeAccountConfig> {
        let doc = NativeAccountConfig::parse(self.get(CONFIG).unwrap_or_default())?;
        if let Some(bytes) = self.get(AUTH) {
            let fields = unique_json_object(std::str::from_utf8(bytes)?).context(UNSUPPORTED)?;
            let mode = fields
                .get("auth_mode")
                .map(|raw| serde_json::from_str::<String>(raw.get()))
                .transpose()?;
            let tokens = fields.get("tokens").is_some_and(|v| v.get() != "null");
            let key = fields
                .get("OPENAI_API_KEY")
                .is_some_and(|v| v.get() != "null");
            ensure!(
                match mode.as_deref() {
                    Some("chatgpt") => tokens && !key,
                    Some("apikey" | "apiKey") => key && !tokens,
                    None => !(key && tokens),
                    _ => false,
                },
                UNSUPPORTED
            );
        }
        Ok(doc)
    }

    pub fn native_login(&self) -> Result<Login> {
        self.native()?;
        #[derive(Deserialize)]
        struct SavedLogin {
            #[serde(rename = "OPENAI_API_KEY")]
            key: Option<Zeroizing<String>>,
            tokens: Option<LoginTokens>,
        }
        #[derive(Deserialize)]
        struct LoginTokens {
            access_token: Zeroizing<String>,
        }
        let Some(bytes) = self.get(AUTH) else {
            return Ok(Login::SignedOut);
        };
        let auth: SavedLogin =
            serde_json::from_slice(bytes).map_err(|_| anyhow::anyhow!(UNSUPPORTED))?;
        match (auth.key, auth.tokens) {
            (Some(key), None) if !key.is_empty() => Ok(Login::ApiKey(key)),
            (None, Some(tokens)) if !tokens.access_token.is_empty() => {
                Ok(Login::ChatGpt(tokens.access_token))
            }
            (None, None) => Ok(Login::SignedOut),
            _ => anyhow::bail!(UNSUPPORTED),
        }
    }

    pub fn chatgpt(&self, auth: &[u8]) -> Result<Self> {
        let config = Zeroizing::new(self.native()?.chatgpt_config()?);
        ensure!(config.len() <= LIMIT && auth.len() <= LIMIT, CHANGED);
        Ok(Self([Some(config), Some(Zeroizing::new(auth.to_vec()))]))
    }

    pub fn api(&self, api: ApiConnection, model: &str) -> Result<Self> {
        let config = Zeroizing::new(self.native()?.api_config(&api.base_url, model)?);
        // Match the file produced by account/login/start so an interrupted
        // rotation can be verified against the pre-dispatch fingerprint.
        let auth = Zeroizing::new(serde_json::to_vec_pretty(&ApiAuth {
            auth_mode: "apikey".into(),
            key: api.key,
        })?);
        ensure!(config.len() <= LIMIT && auth.len() <= LIMIT, CHANGED);
        Ok(Self([Some(config), Some(auth)]))
    }

    pub fn api_key(&self) -> Result<Zeroizing<String>> {
        let auth: ApiAuth = serde_json::from_slice(self.get(AUTH).context(CHANGED)?)
            .map_err(|_| anyhow::anyhow!(CHANGED))?;
        ensure!(auth.auth_mode == "apikey" && !auth.key.is_empty(), CHANGED);
        Ok(auth.key)
    }

    pub fn chatgpt_access(&self) -> Result<Zeroizing<String>> {
        #[derive(Deserialize)]
        struct Login {
            tokens: Tokens,
        }
        #[derive(Deserialize)]
        struct Tokens {
            access_token: Zeroizing<String>,
        }
        let auth: Login = serde_json::from_slice(self.get(AUTH).context(CHANGED)?)
            .map_err(|_| anyhow::anyhow!(CHANGED))?;
        ensure!(!auth.tokens.access_token.is_empty(), CHANGED);
        Ok(auth.tokens.access_token)
    }
}
