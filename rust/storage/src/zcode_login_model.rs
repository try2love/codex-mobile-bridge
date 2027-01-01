use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

pub(crate) const MAX_JWT_BYTES: usize = 16_384;
pub(crate) const MAX_NAME_BYTES: usize = 512;
pub(crate) const MAX_PLAINTEXT_BYTES: usize = 64 * 1024;

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ZcodeLoginStatus {
    pub configured: bool,
    pub provider: Option<String>,
    pub name: Option<String>,
}

pub struct ZcodeLoginSecret {
    jwt: Zeroizing<String>,
    provider: String,
    name: String,
}

impl ZcodeLoginSecret {
    pub fn with_jwt<T>(&self, callback: impl FnOnce(&str) -> T) -> T {
        callback(self.jwt.as_str())
    }

    pub fn provider(&self) -> &str {
        &self.provider
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn status(&self) -> ZcodeLoginStatus {
        ZcodeLoginStatus {
            configured: true,
            provider: Some(self.provider.clone()),
            name: Some(self.name.clone()),
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredLogin {
    version: u8,
    jwt: Zeroizing<String>,
    provider: String,
    name: String,
}

#[derive(Serialize)]
struct StoredLoginRef<'a> {
    version: u8,
    jwt: &'a str,
    provider: &'a str,
    name: &'a str,
}

fn validate(jwt: &str, provider: &str, name: &str) -> Result<()> {
    ensure!(
        !jwt.is_empty()
            && jwt.len() <= MAX_JWT_BYTES
            && jwt.bytes().all(|byte| (0x21..=0x7e).contains(&byte)),
        "ZCode 登录 JWT 无效"
    );
    ensure!(
        matches!(provider, "zai" | "zai_cn" | "bigmodel"),
        "ZCode 登录 provider 无效"
    );
    ensure!(
        name.len() <= MAX_NAME_BYTES && !name.chars().any(char::is_control),
        "ZCode 登录名称无效"
    );
    Ok(())
}

pub(crate) fn encode_login(jwt: &str, provider: &str, name: &str) -> Result<Zeroizing<Vec<u8>>> {
    validate(jwt, provider, name)?;
    let plaintext = Zeroizing::new(serde_json::to_vec(&StoredLoginRef {
        version: 1,
        jwt,
        provider,
        name,
    })?);
    ensure!(
        plaintext.len() <= MAX_PLAINTEXT_BYTES,
        "ZCode 登录资料超过大小限制"
    );
    Ok(plaintext)
}

pub(crate) fn decode_login(plaintext: &[u8]) -> Result<ZcodeLoginSecret> {
    ensure!(
        plaintext.len() <= MAX_PLAINTEXT_BYTES,
        "ZCode 登录资料超过大小限制"
    );
    let mut deserializer = serde_json::Deserializer::from_slice(plaintext);
    let stored = StoredLogin::deserialize(&mut deserializer).context("ZCode 登录资料 JSON 无效")?;
    deserializer.end().context("ZCode 登录资料包含额外内容")?;
    ensure!(stored.version == 1, "ZCode 登录资料版本不受支持");
    validate(stored.jwt.as_str(), &stored.provider, &stored.name)?;
    Ok(ZcodeLoginSecret {
        jwt: stored.jwt,
        provider: stored.provider,
        name: stored.name,
    })
}
