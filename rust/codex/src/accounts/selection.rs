//! The file-backed OpenAI baseline and its Responses API projection. The
//! caller owns filesystem identity, approval and the login file transaction.
use anyhow::{Result, ensure};
use toml_edit::{DocumentMut, Item, Table, value};

const UNSUPPORTED: &str = "请先在 Codex 中核对原生登录、配置组和接入管理方式";

fn managed(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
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

pub struct NativeAccountConfig(DocumentMut);

impl NativeAccountConfig {
    pub fn parse(input: &[u8]) -> Result<Self> {
        let raw = std::str::from_utf8(input)?;
        let doc = raw
            .parse::<DocumentMut>()
            .map_err(|_| anyhow::anyhow!(UNSUPPORTED))?;
        ensure!(!managed(raw), UNSUPPORTED);
        for key in [
            "profile",
            "profiles",
            "model_catalog_json",
            "api_key_helper",
            "credential_store",
            "forced_chatgpt_workspace_id",
            "model_providers",
        ] {
            ensure!(!doc.contains_key(key), UNSUPPORTED);
        }
        for (key, expected) in [
            ("model_provider", "openai"),
            ("cli_auth_credentials_store", "file"),
            ("openai_base_url", "https://api.openai.com/v1"),
        ] {
            ensure!(
                doc.get(key).is_none_or(|v| v.as_str() == Some(expected)),
                UNSUPPORTED
            );
        }
        Ok(Self(doc))
    }

    pub fn chatgpt_config(self) -> Result<Vec<u8>> {
        let mut doc = self.0;
        for key in [
            "chatgpt_base_url",
            "chatgpt_backend_url",
            "auth_issuer",
            "auth_base_url",
        ] {
            ensure!(!doc.contains_key(key), UNSUPPORTED);
        }
        doc["cli_auth_credentials_store"] = value("file");
        doc["model_provider"] = value("openai");
        doc.remove("model");
        doc.remove("openai_base_url");
        if doc.contains_key("forced_login_method") {
            doc["forced_login_method"] = value("chatgpt");
        }
        // Older threads may still name bridge_api. Both IDs must resolve to
        // the official service, with no endpoint inherited from an API row.
        let mut provider = Table::new();
        provider["name"] = value("OpenAI");
        provider["wire_api"] = value("responses");
        provider["requires_openai_auth"] = value(true);
        provider["supports_websockets"] = value(true);
        doc["model_providers"]["bridge_api"] = Item::Table(provider);
        Ok(doc.to_string().into_bytes())
    }

    pub fn api_config(self, base_url: &str, model: &str) -> Result<Vec<u8>> {
        ensure!(
            super::valid_model_id(model) && !managed(base_url),
            UNSUPPORTED
        );
        let mut doc = self.0;
        doc["cli_auth_credentials_store"] = value("file");
        doc["model_provider"] = value("bridge_api");
        doc["model"] = value(model);
        doc.remove("service_tier");
        if doc.contains_key("forced_login_method") {
            doc["forced_login_method"] = value("api");
        }
        // Existing threads can still select the built-in openai provider.
        doc["openai_base_url"] = value(base_url);
        let mut provider = Table::new();
        provider["name"] = value("Bridge API");
        provider["base_url"] = value(base_url);
        provider["wire_api"] = value("responses");
        provider["requires_openai_auth"] = value(true);
        provider["supports_websockets"] = value(false);
        doc["model_providers"]["bridge_api"] = Item::Table(provider);
        Ok(doc.to_string().into_bytes())
    }
}
