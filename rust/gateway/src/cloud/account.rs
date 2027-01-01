//! The only serializable public value is the identity reviewed in the terminal.
use super::exact_origin;
#[cfg(any(target_os = "linux", test))]
use super::{Device, PROTOCOL, response_json};
#[cfg(any(target_os = "linux", test))]
use anyhow::Context;
use anyhow::{Result, ensure};
#[cfg(any(target_os = "linux", test))]
use aws_lc_rs::agreement::{PrivateKey, X25519};
#[cfg(any(target_os = "linux", test))]
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
#[cfg(any(target_os = "linux", test))]
use serde_json::json;
use uuid::Uuid;
#[cfg(any(target_os = "linux", test))]
use zeroize::{Zeroize, Zeroizing};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CloudProfile {
    pub origin: String,
    pub web_origin: String,
    pub account_id: Uuid,
    pub gateway_id: Uuid,
}

impl CloudProfile {
    pub fn validate(&self) -> Result<()> {
        exact_origin(&self.origin)?;
        exact_origin(&self.web_origin)?;
        ensure!(
            !self.account_id.is_nil() && !self.gateway_id.is_nil(),
            "云账号身份无效"
        );
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg(any(target_os = "linux", test))]
pub(super) struct Credential {
    pub profile: CloudProfile,
    private_key: [u8; 32],
    pub device_token: String,
    pub access_token: String,
}

#[cfg(any(target_os = "linux", test))]
impl Drop for Credential {
    fn drop(&mut self) {
        self.private_key.zeroize();
        self.access_token.zeroize();
        self.device_token.zeroize();
    }
}

#[cfg(any(target_os = "linux", test))]
impl Credential {
    pub fn new(profile: CloudProfile) -> Self {
        Self {
            profile,
            private_key: rand::random(),
            device_token: String::new(),
            access_token: String::new(),
        }
    }

    pub async fn register(&mut self, client: &reqwest::Client, token: &str) -> Result<()> {
        self.profile.validate()?;
        let profile = &self.profile;
        let key = PrivateKey::from_private_key(&X25519, &self.private_key)
            .map_err(|_| anyhow::anyhow!("云设备密钥无效"))?;
        let public = key
            .compute_public_key()
            .map_err(|_| anyhow::anyhow!("云设备公钥不可用"))?;
        let encoded = STANDARD.encode(public.as_ref());
        let result = response_json(client.post(format!("{}/v1/gateways/enroll", profile.origin))
            .bearer_auth(token).json(&json!({
                "id":profile.gateway_id, "name":format!("Linux {}", &profile.gateway_id.simple().to_string()[..8]),
                "control_public_key": encoded,
            }))).await?;
        ensure!(
            result["role"] == "gateway" && result["control_public_key"] == encoded,
            "云设备登记回执不匹配"
        );
        let device: Device = serde_json::from_value(result)?;
        ensure!(
            device.id == profile.gateway_id
                && device.account_id == profile.account_id
                && (32..=4096).contains(&device.device_token.len())
                && device.device_token.bytes().all(|b| b.is_ascii_graphic()),
            "云设备身份不匹配"
        );
        self.device_token = device.device_token;
        self.access_token = token.to_owned();
        Ok(())
    }
}

#[cfg(any(target_os = "linux", test))]
pub(super) async fn login(
    client: &reqwest::Client,
    origin: &str,
    login: &str,
    password: &str,
) -> Result<(CloudProfile, Zeroizing<String>)> {
    exact_origin(origin)?;
    ensure!(
        !login.is_empty() && login.len() <= 320 && !password.is_empty() && password.len() <= 1024,
        "请检查账号和密码"
    );
    let caps = response_json(client.get(format!("{origin}/v1/capabilities"))).await?;
    let web = &caps["web_client"];
    let transport = &caps["transport"];
    ensure!(
        web["enabled"] == true
            && web["protocol"] == PROTOCOL
            && transport["protocol"] == "vnt-v1"
            && transport["web"] == true
            && transport["control"] == "bridge-control-v1",
        "该服务未启用当前云网页协议"
    );
    let web_origin = web["origin"].as_str().context("缺少网页来源")?;
    exact_origin(web_origin)?;
    let mut result = response_json(
        client
            .post(format!("{origin}/v1/auth/login"))
            .json(&json!({"login":login, "password":password})),
    )
    .await?;
    let profile = CloudProfile {
        origin: origin.to_owned(),
        web_origin: web_origin.to_owned(),
        account_id: serde_json::from_value(result["account"]["id"].take())?,
        gateway_id: Uuid::new_v4(),
    };
    profile.validate()?;
    let access = Zeroizing::new(serde_json::from_value::<String>(
        result["access_token"].take(),
    )?);
    ensure!(
        !access.is_empty() && access.len() <= 4096 && access.bytes().all(|b| b.is_ascii_graphic())
    );
    Ok((profile, access))
}

#[cfg(any(target_os = "linux", test))]
pub(super) async fn logout(client: &reqwest::Client, origin: &str, token: &str) -> Result<()> {
    let request = client
        .post(format!("{origin}/v1/auth/logout"))
        .bearer_auth(token)
        .json(&json!({}));
    let receipt = response_json(request).await?;
    ensure!(receipt["logged_out"] == true, "云端退出回执无效");
    Ok(())
}
