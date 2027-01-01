//! Only the Linux helper handles native account bytes. The snapshot uses the
//! original file names, base64 and explicit nulls, including missing files.
use super::{LIMIT, digest, edit, read_file};
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use bridge_domain::WslProvider;
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::Path};
use toml_edit::{DocumentMut, Item, value};
use zeroize::Zeroizing;

#[derive(Clone, Eq, PartialEq)]
pub(super) struct NativeFiles(BTreeMap<&'static str, Option<Zeroizing<Vec<u8>>>>);

fn names(provider: WslProvider) -> [&'static str; 2] {
    match provider {
        WslProvider::Codex => ["auth.json", "config.toml"],
        WslProvider::Claude => [".credentials.json", "settings.json"],
    }
}

impl NativeFiles {
    pub fn read(root: &Path, uid: u32, provider: WslProvider) -> Result<Self> {
        let mut files = BTreeMap::new();
        for name in names(provider) {
            files.insert(name, read_file(&root.join(name), uid)?);
        }
        Ok(Self(files))
    }

    pub fn decode(provider: WslProvider, snapshot: &Value) -> Result<Self> {
        let values = snapshot.as_object().context("invalid native snapshot")?;
        ensure!(values.len() == 2);
        let mut files = BTreeMap::new();
        for name in names(provider) {
            let bytes = match values.get(name) {
                Some(Value::String(data)) => Some(Zeroizing::new(STANDARD.decode(data)?)),
                Some(Value::Null) => None,
                _ => anyhow::bail!("incomplete native snapshot"),
            };
            files.insert(name, bytes);
        }
        Ok(Self(files))
    }

    pub fn encode(&self) -> Value {
        let mut result = json!({});
        for (name, bytes) in &self.0 {
            result[*name] = json!(bytes.as_ref().map(|data| STANDARD.encode(data.as_slice())));
        }
        result
    }

    pub fn identity(&self) -> Result<String> {
        Ok(digest(serde_json::to_vec_pretty(&self.encode())?))
    }

    pub fn hashes(&self) -> Value {
        let mut result = json!({});
        for (name, bytes) in &self.0 {
            result[*name] = json!(bytes.as_ref().map(|data| digest(data.to_vec())));
        }
        result
    }

    pub fn names(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.0.keys().copied()
    }

    pub fn get(&self, name: &str) -> Option<&[u8]> {
        self.0[name].as_ref().map(|v| v.as_slice())
    }

    pub fn copy_from(&mut self, other: &Self, name: &'static str) {
        self.0.insert(name, other.0[name].clone());
    }

    fn set(&mut self, name: &'static str, data: Vec<u8>) -> Result<()> {
        ensure!(data.len() as u64 <= LIMIT);
        self.0.insert(name, Some(Zeroizing::new(data)));
        Ok(())
    }

    fn codex(&self) -> Result<(DocumentMut, String)> {
        let raw = std::str::from_utf8(self.get("config.toml").unwrap_or_default())?;
        ensure!(!managed_url(raw), "managed provider");
        let doc = raw
            .parse::<DocumentMut>()
            .map_err(|_| anyhow::anyhow!("invalid Codex TOML"))?;
        for key in [
            "model_catalog_json",
            "profile",
            "profiles",
            "credential_store",
            "api_key_helper",
            "forced_chatgpt_workspace_id",
        ] {
            ensure!(!doc.contains_key(key), "managed Codex configuration");
        }
        ensure!(
            doc.get("cli_auth_credentials_store")
                .is_none_or(|v| v.as_str() == Some("file"))
        );
        let selected = match doc.get("model_provider") {
            Some(item) => item.as_str().context("invalid provider")?,
            None => "openai",
        }
        .to_owned();
        ensure!(
            !selected.is_empty()
                && selected
                    .bytes()
                    .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, b'_' | b'-'))
        );
        if let Some(providers) = doc.get("model_providers") {
            let providers = providers.as_table().context("unsupported providers")?;
            ensure!(selected == "openai" || providers.contains_key(&selected));
            for (id, item) in providers {
                let table = item.as_table().context("unsupported provider table")?;
                for key in [
                    "env_key",
                    "env_http_headers",
                    "auth",
                    "aws",
                    "query_params",
                    "gateway_oauth",
                ] {
                    ensure!(
                        !table.contains_key(key),
                        "external or static authentication"
                    );
                }
                if let Some(headers) = table.get("http_headers") {
                    ensure!(id == selected, "external authentication");
                    let headers = headers.as_table().context("invalid provider headers")?;
                    for (name, value) in headers {
                        ensure!(
                            matches!(
                                name.to_ascii_lowercase().as_str(),
                                "authorization" | "x-openai-actor-authorization"
                            ) && value.as_str().is_some(),
                            "external authentication"
                        );
                    }
                }
                if let Some(token) = table.get("experimental_bearer_token") {
                    ensure!(
                        id == selected && token.as_str().is_some(),
                        "external authentication"
                    );
                }
                if id == selected {
                    ensure!(
                        table
                            .get("wire_api")
                            .is_none_or(|v| v.as_str() == Some("responses"))
                    );
                } else {
                    ensure!(
                        table
                            .get("requires_openai_auth")
                            .is_none_or(|v| v.as_bool() == Some(false))
                    );
                    ensure!(id != "openai" || !table.contains_key("base_url"));
                }
            }
        } else {
            ensure!(selected == "openai");
        }
        Ok((doc, selected))
    }

    fn claude(&self) -> Result<Value> {
        let settings: Value = serde_json::from_slice(self.get("settings.json").unwrap_or(b"{}"))?;
        ensure!(settings.is_object());
        for key in ["apiKeyHelper", "forceLoginMethod", "forceLoginOrgUUID"] {
            ensure!(settings.get(key).is_none());
        }
        if let Some(env) = settings.get("env") {
            ensure!(env.is_object());
            for key in [
                "CLAUDE_CODE_OAUTH_TOKEN",
                "CLAUDE_CODE_USE_BEDROCK",
                "CLAUDE_CODE_USE_VERTEX",
                "CLAUDE_CODE_USE_FOUNDRY",
            ] {
                ensure!(env.get(key).is_none());
            }
            if let Some(url) = env.get("ANTHROPIC_BASE_URL") {
                ensure!(!managed_url(url.as_str().context("invalid Claude URL")?));
            }
        }
        Ok(settings)
    }

    pub fn check_capture(&self, provider: WslProvider, root: &Path) -> Result<()> {
        self.check_configuration(provider, root)?;
        if provider == WslProvider::Codex {
            let (config, selected) = self.codex()?;
            if let Some(table) = config
                .get("model_providers")
                .and_then(|map| map.get(&selected))
            {
                ensure!(
                    table.get("http_headers").is_none()
                        && table.get("experimental_bearer_token").is_none(),
                    "static authentication"
                );
            }
        }
        Ok(())
    }

    pub fn check_configuration(&self, provider: WslProvider, root: &Path) -> Result<()> {
        match provider {
            WslProvider::Codex => {
                self.codex()?;
            }
            WslProvider::Claude => {
                for file in [
                    root.join("managed-settings.json"),
                    "/etc/claude-code/managed-settings.json".into(),
                ] {
                    ensure!(
                        file.symlink_metadata()
                            .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
                    );
                }
                self.claude()?;
            }
        }
        Ok(())
    }

    pub fn prepare(mut self, provider: WslProvider, row: &Value) -> Result<Self> {
        let key = row["key"].as_str().context("missing API key")?;
        let url = row["baseUrl"].as_str().context("missing URL")?;
        let model = row["model"].as_str().context("missing model")?;
        ensure!(edit::valid_url(url) && !managed_url(url));
        ensure!(!key.trim().is_empty() && key.len() <= 8192 && !key.chars().any(char::is_control));
        match provider {
            WslProvider::Codex => {
                let (mut config, selected) = self.codex()?;
                config["model_provider"] = value(&selected);
                config["model"] = value(model);
                config["cli_auth_credentials_store"] = value("file");
                config["openai_base_url"] = value(url);
                config.remove("service_tier");
                if config.contains_key("forced_login_method") {
                    config["forced_login_method"] = value("api");
                }
                if selected == "openai" {
                    // Codex reserves this ID. Its endpoint comes from openai_base_url.
                    if let Some(providers) = config
                        .get_mut("model_providers")
                        .and_then(Item::as_table_mut)
                    {
                        providers.remove("openai");
                    }
                } else {
                    let table = config["model_providers"][&selected]
                        .as_table_mut()
                        .context("invalid provider table")?;
                    // Retain the ID used by saved threads without forwarding old credentials.
                    table.remove("http_headers");
                    table.remove("experimental_bearer_token");
                    if table.get("name").is_none() {
                        table["name"] = value("WSL API");
                    }
                    table["base_url"] = value(url);
                    table["requires_openai_auth"] = value(true);
                    table["wire_api"] = value("responses");
                    table["supports_websockets"] = value(false);
                }
                self.set("config.toml", config.to_string().into_bytes())?;
                self.set(
                    "auth.json",
                    serde_json::to_vec_pretty(
                        &json!({"auth_mode":"apikey", "OPENAI_API_KEY":key}),
                    )?,
                )?;
            }
            WslProvider::Claude => {
                let mut settings = self.claude()?;
                let env = settings
                    .as_object_mut()
                    .context("invalid settings")?
                    .entry("env")
                    .or_insert(json!({}));
                let env = env.as_object_mut().context("invalid environment")?;
                env.remove("ANTHROPIC_API_KEY");
                env.remove("ANTHROPIC_AUTH_TOKEN");
                let header = match row["authScheme"].as_str() {
                    Some("x-api-key") => "ANTHROPIC_API_KEY",
                    Some("bearer") => "ANTHROPIC_AUTH_TOKEN",
                    _ => anyhow::bail!("unsupported Claude authentication"),
                };
                env.insert(header.into(), json!(key));
                env.insert("ANTHROPIC_BASE_URL".into(), json!(url));
                env.insert("ANTHROPIC_MODEL".into(), json!(model));
                self.set("settings.json", serde_json::to_vec_pretty(&settings)?)?;
            }
        }
        Ok(self)
    }
}

fn managed_url(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    [
        "magpie",
        "cc-switch",
        "cc_switch",
        "localhost:3425",
        "127.0.0.1:3425",
        "[::1]:3425",
    ]
    .iter()
    .any(|marker| lower.contains(marker))
}
