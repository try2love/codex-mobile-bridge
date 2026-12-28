//! Parse only file-backed Responses API settings. The desktop owns path
//! selection, authorization, and the lifetime of each scanned candidate.
use super::valid_model_id;
use crate::catalog::magpie_managed;
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use serde_json::{Value, json};

const OPENAI_URL: &str = "https://api.openai.com/v1";
const MAX_CANDIDATES: usize = 128;

// Intentionally neither Debug nor Serialize. This is never a renderer DTO.
pub struct LocalApiCandidate {
    pub name: String,
    pub model: String,
    pub base_url: String,
    pub key: String,
}

#[derive(Deserialize)]
struct ApiAuth {
    #[serde(rename = "OPENAI_API_KEY")]
    key: Option<String>,
    auth_mode: Option<String>,
    tokens: Option<serde::de::IgnoredAny>,
}

fn official_key(auth: Option<&[u8]>) -> Result<Option<String>> {
    let Some(bytes) = auth else { return Ok(None) };
    let auth: ApiAuth =
        serde_json::from_slice(bytes).map_err(|_| anyhow::anyhow!("无法解析 Codex 登录配置"))?;
    if auth.tokens.is_some()
        || !matches!(auth.auth_mode.as_deref(), None | Some("apikey" | "apiKey"))
    {
        return Ok(None);
    }
    Ok(auth.key.filter(|key| !key.is_empty()))
}

pub fn local_api_candidates(
    config: Option<&[u8]>,
    auth: Option<&[u8]>,
) -> Result<Vec<LocalApiCandidate>> {
    let text = std::str::from_utf8(config.unwrap_or_default()).context("Codex 配置编码无效")?;
    // TOML diagnostics contain the original source line, possibly a credential.
    let config: Value = toml::from_str(text).map_err(|_| anyhow::anyhow!("无法解析 Codex 配置"))?;
    let mut providers = match config.get("model_providers") {
        Some(table) => table.as_object().context("Codex 提供商配置无效")?.clone(),
        None => Default::default(),
    };
    let profiles = config
        .get("profiles")
        .map(|value| value.as_object().context("Codex 配置组无效"))
        .transpose()?;
    let official = official_key(auth)?;
    if official.is_some() {
        providers.entry("openai").or_insert_with(|| json!({}));
    }
    ensure!(
        providers.len() <= MAX_CANDIDATES && profiles.is_none_or(|p| p.len() <= MAX_CANDIDATES),
        "Codex 配置项过多"
    );
    let mut rows = Vec::new();
    for (provider, definition) in &providers {
        if !definition.is_object()
            || provider.eq_ignore_ascii_case("cc-switch")
            || provider.eq_ignore_ascii_case("magpie")
            || magpie_managed(&config, &Value::Null, provider)?
            || definition
                .get("wire_api")
                .is_some_and(|wire| wire != "responses")
            || [
                "env_key",
                "env_http_headers",
                "http_headers",
                "auth",
                "aws",
                "gateway_oauth",
                "query_params",
            ]
            .iter()
            .any(|field| definition.get(field).is_some())
        {
            continue;
        }
        let url = match definition.get("base_url") {
            Some(value) => value.as_str().context("Codex API 地址无效")?,
            None if provider == "openai" => match config.get("openai_base_url") {
                Some(value) => value.as_str().context("OpenAI 地址无效")?,
                None => OPENAI_URL,
            },
            None => continue,
        };
        // A file may define an arbitrary provider endpoint. Never send the
        // separate official key there, even if requires_openai_auth is true.
        let key = match definition.get("experimental_bearer_token") {
            Some(value)
                if definition
                    .get("requires_openai_auth")
                    .is_none_or(|v| v == false) =>
            {
                value.as_str()
            }
            None if provider == "openai" && url.trim_end_matches('/') == OPENAI_URL => {
                official.as_deref()
            }
            _ => None,
        };
        let Some(key) = key.filter(|key| !key.is_empty() && key.len() <= 8192) else {
            continue;
        };
        if url.len() > 2000 || url.contains(key) {
            continue;
        }
        let default_model = config["model"].as_str().unwrap_or_default();
        let mut add = |name: String, model: &str| -> Result<()> {
            if name.trim().is_empty()
                || name.chars().count() > 80
                || name.chars().any(char::is_control)
                || name.contains(key)
                || model.contains(key)
            {
                return Ok(());
            }
            ensure!(rows.len() < MAX_CANDIDATES, "Codex 配置项过多");
            rows.push(LocalApiCandidate {
                name,
                base_url: url.into(),
                key: key.into(),
                model: if valid_model_id(model) {
                    model.into()
                } else {
                    String::new()
                },
            });
            Ok(())
        };
        add(provider.clone(), default_model)?;
        for (label, profile) in profiles.into_iter().flatten() {
            if !profile.is_object()
                || label.eq_ignore_ascii_case("cc-switch")
                || profile.get("model_providers").is_some()
                || profile.get("openai_base_url").is_some()
                || profile
                    .get("model_provider")
                    .or_else(|| config.get("model_provider"))
                    .map_or(Some("openai"), Value::as_str)
                    != Some(provider.as_str())
                || magpie_managed(&config, profile, provider)?
            {
                continue;
            }
            add(
                format!("{provider} / {label}"),
                profile["model"].as_str().unwrap_or(default_model),
            )?;
        }
    }
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_api_credentials_cannot_follow_an_override_or_an_external_controller() -> Result<()> {
        let auth = br#"{"auth_mode":"apikey","OPENAI_API_KEY":"fixture-official-key"}"#;
        let official = local_api_candidates(None, Some(auth))?;
        assert_eq!(official.len(), 1);
        assert_eq!(official[0].base_url, OPENAI_URL);
        let overrides = br#"
            openai_base_url = 'https://other.invalid/v1'
            [model_providers.third_party]
            base_url = 'https://other.invalid/v1'
            requires_openai_auth = true
            [model_providers.cc-switch]
            base_url = 'https://external.invalid/v1'
            experimental_bearer_token = 'fake-cc'
            [model_providers.custom]
            base_url = 'http://127.0.0.1:3425/v1'
            experimental_bearer_token = 'fake-managed'
        "#;
        assert!(local_api_candidates(Some(overrides), Some(auth))?.is_empty());
        for unsupported in [
            "env_key='EXAMPLE'",
            "wire_api='chat'",
            "http_headers={Test='value'}",
            "query_params={a='b'}",
        ] {
            let config = format!(
                "[model_providers.api]\nbase_url='https://api.invalid'\nexperimental_bearer_token='fixture-key'\n{unsupported}"
            );
            assert!(local_api_candidates(Some(config.as_bytes()), None)?.is_empty());
        }
        let malformed = b"experimental_bearer_token='fixture-secret";
        let error = local_api_candidates(Some(malformed), None).err().unwrap();
        assert!(!format!("{error:#}").contains("fixture-secret"));
        Ok(())
    }
}
