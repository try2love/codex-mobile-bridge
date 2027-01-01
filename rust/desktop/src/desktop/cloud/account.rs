use super::{Console, client, response};
use anyhow::{Context, Result, ensure};
use aws_lc_rs::agreement::{PrivateKey, X25519};
use base64::{Engine, engine::general_purpose::STANDARD};
use bridge_storage::cloud::{AccountStore, exact_origin};
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::PathBuf;
use tokio::task::spawn_blocking;
use uuid::Uuid;
use zeroize::Zeroizing;

#[derive(Deserialize)]
#[serde(tag = "action", deny_unknown_fields)]
enum Request {
    #[serde(rename = "devices")]
    Devices {
        profile_id: String,
        connection_generation: u64,
    },
    #[serde(rename = "access")]
    Access {
        profile_id: String,
        connection_generation: u64,
        binding_id: Uuid,
        allowed: bool,
        expected_revision: u64,
        #[serde(default)]
        confirm_pairing: bool,
        replace_binding_id: Option<Uuid>,
    },
    #[serde(rename = "status")]
    Status {
        profile_id: Option<String>,
        connection_generation: Option<u64>,
    },
    #[serde(rename = "capabilities")]
    Capabilities { origin: String },
    #[serde(rename = "sponsorship")]
    Sponsorship { origin: String },
    #[serde(rename = "login")]
    Login {
        origin: String,
        login: String,
        password: Zeroizing<String>,
        name: Option<String>,
        profile_id: Option<String>,
        connection_generation: Option<u64>,
    },
    #[serde(rename = "set-enabled")]
    SetEnabled {
        profile_id: String,
        connection_generation: u64,
        enabled: bool,
    },
    #[serde(rename = "logout")]
    Logout {
        profile_id: String,
        connection_generation: u64,
    },
    #[serde(rename = "redeem")]
    Redeem {
        profile_id: String,
        connection_generation: u64,
        code: Zeroizing<String>,
    },
    #[serde(rename = "web-access")]
    WebAccess {
        profile_id: String,
        connection_generation: u64,
        origin: String,
        account_id: Uuid,
        gateway_id: Uuid,
        allowed: bool,
        expected_revision: u64,
    },
    #[serde(rename = "open-web")]
    OpenWeb {
        profile_id: String,
        connection_generation: u64,
        origin: String,
        account_id: Uuid,
        gateway_id: Uuid,
        expected_revision: u64,
        web_origin: String,
    },
    #[serde(rename = "signup-code")]
    SignupCode { origin: String, login: String },
    #[serde(rename = "signup-verify")]
    SignupVerify {
        origin: String,
        login: String,
        verification_code: Zeroizing<String>,
    },
    #[serde(rename = "register")]
    Register {
        origin: String,
        login: String,
        password: Zeroizing<String>,
        registration_token: Zeroizing<String>,
    },
    #[serde(rename = "forgot")]
    Forgot { origin: String, login: String },
}

pub(super) async fn action(console: &Console, root: PathBuf, mut value: Value) -> Result<Value> {
    value
        .as_object_mut()
        .context("无效的云账号请求")?
        .remove("dataDir");
    let request: Request =
        serde_json::from_value(value).map_err(|_| anyhow::anyhow!("无效的云账号请求"))?;
    match request {
        Request::Devices {
            profile_id,
            connection_generation,
        } => {
            let credential =
                credential(root.clone(), profile_id.clone(), connection_generation).await?;
            let value = serde_json::from_slice::<Value>(
                &response(
                    client()?
                        .get(format!("{}/v1/gateway/bindings", credential.origin))
                        .bearer_auth(credential.device_token.as_str()),
                )
                .await?,
            )?;
            let rows: Vec<bridge_storage::cloud::MobileBinding> =
                serde_json::from_value(value["bindings"].clone())?;
            ensure!(
                value["next_cursor"].is_null() || value["next_cursor"] == "",
                "设备目录超过当前管理上限"
            );
            spawn_blocking(move || {
                let accounts = AccountStore::open(root)?;
                let mut view =
                    accounts.mobile_directory(&profile_id, connection_generation, &rows)?;
                if let Some(devices) = view["devices"].as_array_mut() {
                    for device in devices {
                        if device["proof_verified"] != true {
                            continue;
                        }
                        let binding: Uuid = serde_json::from_value(device["binding_id"].clone())?;
                        if let Some(proof) =
                            accounts.mobile_pairing(&profile_id, connection_generation, binding)?
                        {
                            let safety = proof["safety_code"]
                                .as_str()
                                .context("配对核对码缺失")?
                                .replace(' ', "");
                            let token = proof["scan_token"].as_str().context("配对二维码缺失")?;
                            let code = format!("bridge-pair:v1:{binding}:{safety}:{token}");
                            let image = qrcode::QrCode::new(&code)?
                                .render::<qrcode::render::svg::Color>()
                                .min_dimensions(320, 320)
                                .build();
                            device["pairing_code"] = json!(code);
                            device["pairing_image"] = json!(format!(
                                "data:image/svg+xml;base64,{}",
                                STANDARD.encode(image)
                            ));
                        }
                    }
                }
                Ok::<_, anyhow::Error>(view)
            })
            .await?
        }
        Request::Access {
            profile_id,
            connection_generation,
            binding_id,
            allowed,
            expected_revision,
            confirm_pairing,
            replace_binding_id,
        } => {
            ensure!(
                !binding_id.is_nil()
                    && expected_revision < (1_u64 << 53) - 1
                    && (!confirm_pairing || allowed),
                "设备授权参数无效"
            );
            let _write = console.acquire_write_gate().await;
            let credential =
                credential(root.clone(), profile_id.clone(), connection_generation).await?;
            let bytes = response(
                client()?
                    .get(format!(
                        "{}/v1/gateway/bindings/{binding_id}",
                        credential.origin
                    ))
                    .bearer_auth(credential.device_token.as_str()),
            )
            .await?;
            let binding: bridge_storage::cloud::MobileBinding = serde_json::from_slice(&bytes)?;
            ensure!(binding.id == binding_id, "设备身份已变化");
            if let Some(replace) = replace_binding_id {
                ensure!(
                    !replace.is_nil()
                        && replace != binding_id
                        && confirm_pairing
                        && binding.replaces_binding_id == replace.to_string(),
                    "替换设备已变化"
                );
            }
            let source = root.clone();
            let id = profile_id.clone();
            let selected = binding.clone();
            super::super::gateway::disconnect_cloud(console, &profile_id).await;
            let (mobile, operation) = spawn_blocking(move || {
                AccountStore::open(source)?.begin_mobile_access(
                    &id,
                    connection_generation,
                    &selected,
                    allowed,
                    expected_revision,
                    confirm_pairing,
                )
            })
            .await??;
            let body = json!({"allowed":allowed,"expected_revision":expected_revision,"mobile_public_key":mobile,"confirm_pairing":confirm_pairing,
                "replace_binding_id":replace_binding_id.map(|id|id.to_string()).unwrap_or_default()});
            let selected_profile = profile_id.clone();
            let confirmed = async {
                let bytes = post(
                    &credential.origin,
                    &format!("/v1/gateway/bindings/{binding_id}/access"),
                    &body,
                    Some(&credential.device_token),
                )
                .await?;
                let result: bridge_storage::cloud::MobileBinding = serde_json::from_slice(&bytes)?;
                ensure!(
                    result.id == binding_id
                        && result.installation_id == binding.installation_id
                        && result.mobile_public_key == binding.mobile_public_key,
                    "云设备授权回执身份不匹配"
                );
                spawn_blocking(move || {
                    AccountStore::open(root)?.finish_mobile_access(
                        &profile_id,
                        connection_generation,
                        &result,
                        operation,
                        allowed,
                        expected_revision,
                    )
                })
                .await??;
                Ok::<_, anyhow::Error>(())
            }
            .await;
            super::super::gateway::clear_mobile_denial(console, &selected_profile).await;
            let _ = super::super::gateway::cloud_status(console).await;
            let mut result = json!({"binding_id":binding_id,"allowed":allowed && confirmed.is_ok(),"remote_access_confirmed":confirmed.is_ok()});
            if confirmed.is_err() {
                result["access_error"] = json!("device_access_unconfirmed");
            }
            Ok(result)
        }
        Request::Status {
            profile_id,
            connection_generation,
        } => {
            let status = super::super::gateway::cloud_status(console).await?;
            let Some(id) = profile_id else {
                return Ok(status);
            };
            let selected = selected(&status, &id);
            if selected["configured"] == true {
                ensure!(
                    connection_generation
                        .is_none_or(|generation| selected["connection_generation"] == generation),
                    "云账号连接已变化，请刷新"
                );
            }
            Ok(selected)
        }
        Request::Capabilities { origin } => capabilities(&origin).await,
        Request::Sponsorship { origin } => {
            exact_origin(&origin)?;
            ensure!(
                origin == "https://bridge.apijr.xyz",
                "sponsorship_unavailable"
            );
            get(&origin, "/v1/sponsorship").await
        }
        Request::Login {
            origin,
            login,
            password,
            name,
            profile_id,
            connection_generation,
        } => {
            let _write = console.acquire_write_gate().await;
            if let Some(id) = &profile_id {
                let root = root.clone();
                let id = id.clone();
                let generation = connection_generation.context("云账号代次缺失")?;
                spawn_blocking(move || AccountStore::open(root)?.check(&id, generation)).await??;
            } else {
                ensure!(connection_generation.is_none(), "无效的云账号代次");
            }
            validate_login(&login)?;
            ensure!(
                !password.is_empty() && password.len() <= 1024,
                "请检查账号和密码"
            );
            let caps = capabilities(&origin).await?;
            ensure!(
                caps["transport"]["protocol"] == "vnt-v1"
                    && caps["transport"]["control"] == "bridge-control-v1",
                "该服务不支持当前传输协议"
            );
            let name = name.unwrap_or_else(|| format!("{} desktop", std::env::consts::OS));
            ensure!(
                !name.is_empty() && name.len() <= 100 && !name.chars().any(char::is_control),
                "设备名称无效"
            );
            let bytes = post(
                &origin,
                "/v1/auth/login",
                &json!({"login":login,"password":password.as_str()}),
                None,
            )
            .await?;
            #[derive(Deserialize)]
            struct Tokens {
                access_token: Zeroizing<String>,
            }
            let tokens: Tokens = serde_json::from_slice(&bytes)?;
            ensure!(
                (1..=4096).contains(&tokens.access_token.len())
                    && tokens
                        .access_token
                        .bytes()
                        .all(|byte| byte.is_ascii_graphic()),
                "云登录回执令牌无效"
            );
            let source = root.clone();
            let source_origin = origin.clone();
            let enrollment = spawn_blocking(move || {
                let mut accounts = AccountStore::open(source)?;
                accounts
                    .reserve(
                        &source_origin,
                        &login,
                        &bytes,
                        profile_id.as_deref().zip(connection_generation),
                    )
                    .map(|enrollment| (enrollment, bytes))
            })
            .await?;
            let (enrollment, _bytes) = match enrollment {
                Ok(result) => result,
                Err(error) => {
                    let _ = post(
                        &origin,
                        "/v1/auth/logout",
                        &json!({}),
                        Some(&tokens.access_token),
                    )
                    .await;
                    return Err(error);
                }
            };
            // Reservation has already disabled the old generation. Cancel its live streams
            // before dispatching the one enrollment request.
            super::super::gateway::cloud_status(console).await?;
            let private = Zeroizing::new(STANDARD.decode(enrollment.control_private.as_str())?);
            let key = PrivateKey::from_private_key(&X25519, &private)
                .map_err(|_| anyhow::anyhow!("云设备私钥无效"))?;
            let public = key
                .compute_public_key()
                .map_err(|_| anyhow::anyhow!("云设备公钥不可用"))?;
            let public = STANDARD.encode(public.as_ref());
            let reply = post(
                &origin,
                "/v1/gateways/enroll",
                &json!({"id":enrollment.gateway_id,"name":name,"control_public_key":public}),
                Some(&tokens.access_token),
            )
            .await?;
            #[derive(Deserialize)]
            struct Device {
                id: Uuid,
                account_id: Uuid,
                role: String,
                control_public_key: String,
                device_token: Zeroizing<String>,
            }
            let device: Device = serde_json::from_slice(&reply)?;
            ensure!(
                device.role == "gateway" && device.control_public_key == public,
                "云设备登记回执不匹配"
            );
            let id = enrollment.profile_id.clone();
            let old_access = enrollment.previous_access.clone();
            spawn_blocking(move || {
                AccountStore::open(root)?.finish(
                    &enrollment,
                    device.id,
                    device.account_id,
                    &device.device_token,
                )
            })
            .await??;
            let mut status = selected(&super::super::gateway::cloud_status(console).await?, &id);
            if !old_access.is_empty() && old_access.as_str() != tokens.access_token.as_str() {
                let confirmed = post(&origin, "/v1/auth/logout", &json!({}), Some(&old_access))
                    .await
                    .and_then(|reply| {
                        Ok(serde_json::from_slice::<Value>(&reply)?["logged_out"] == true)
                    })
                    .unwrap_or(false);
                if !confirmed {
                    status["previous_logout_error"] =
                        json!("云端旧登录会话退出未确认，请核对登录会话");
                }
            }
            Ok(status)
        }
        Request::SetEnabled {
            profile_id,
            connection_generation,
            enabled,
        } => {
            let _write = console.acquire_write_gate().await;
            let id = profile_id.clone();
            spawn_blocking(move || {
                AccountStore::open(root)?.set_enabled(&id, connection_generation, enabled)
            })
            .await??;
            Ok(selected(
                &super::super::gateway::cloud_status(console).await?,
                &profile_id,
            ))
        }
        Request::Logout {
            profile_id,
            connection_generation,
        } => {
            let _write = console.acquire_write_gate().await;
            let id = profile_id.clone();
            let logout = spawn_blocking(move || {
                AccountStore::open(root)?.logout(&id, connection_generation)
            })
            .await??;
            let status = super::super::gateway::cloud_status(console).await?;
            let mut result = json!({"configured":false,"profile_id":profile_id,"profiles_generation":status["profiles_generation"],"remote_logout_confirmed":false});
            if !logout.access_token.is_empty() {
                let confirmed = post(
                    &logout.origin,
                    "/v1/auth/logout",
                    &json!({}),
                    Some(&logout.access_token),
                )
                .await
                .and_then(
                    |reply| Ok(serde_json::from_slice::<Value>(&reply)?["logged_out"] == true),
                )
                .unwrap_or(false);
                if !confirmed {
                    result["logout_error"] = json!("云端退出未确认，请核对云账号登录会话");
                }
                result["remote_logout_confirmed"] = json!(confirmed);
            }
            if let Some(error) = logout.credential_clear_error {
                result["credential_clear_error"] = json!(error);
            }
            Ok(result)
        }
        Request::Redeem {
            profile_id,
            connection_generation,
            code,
        } => {
            ensure!(
                (1..=128).contains(&code.len()) && code.bytes().all(|byte| byte.is_ascii_graphic()),
                "兑换码无效"
            );
            let _write = console.acquire_write_gate().await;
            let id = profile_id.clone();
            let expiry = spawn_blocking(move || {
                bridge_storage::cloud::ExpiryCheck::open(root, id, connection_generation)
            })
            .await??;
            let session = super::authorized(expiry.clone(), false).await?;
            let receipt = post(
                session.origin(),
                "/v1/account/redeem",
                &json!({"code":code.as_str(),"request_id":Uuid::new_v4()}),
                Some(session.access()?),
            )
            .await?;
            #[derive(Deserialize)]
            struct Redemption {
                id: Uuid,
                days: u32,
                expires_at: String,
                created_at: String,
            }
            let receipt: Redemption = serde_json::from_slice(&receipt)?;
            ensure!(
                !receipt.id.is_nil()
                    && receipt.days > 0
                    && !receipt.expires_at.is_empty()
                    && !receipt.created_at.is_empty(),
                "兑换回执未确认，请核对服务期限"
            );
            let entitlement = super::response(
                client()?
                    .get(format!("{}/v1/account/entitlement", session.origin()))
                    .bearer_auth(session.access()?),
            )
            .await
            .and_then(|bytes| Ok(serde_json::from_slice(&bytes)?));
            let entitlement = spawn_blocking(move || expiry.finish(entitlement)).await?;
            let mut result = json!({"redeemed":true,"profile_id":profile_id,"connection_generation":connection_generation});
            match entitlement {
                Ok(entitlement) => {
                    result["entitlement"] = serde_json::to_value(entitlement)?;
                }
                Err(_) => {
                    result["refresh_error"] = json!("service_status_unavailable");
                }
            }
            result["cloud"] = selected(
                &super::super::gateway::cloud_status(console).await?,
                &profile_id,
            );
            Ok(result)
        }
        Request::WebAccess {
            profile_id,
            connection_generation,
            origin,
            account_id,
            gateway_id,
            allowed,
            expected_revision,
        } => {
            let _write = console.acquire_write_gate().await;
            let current = selected(
                &super::super::gateway::cloud_status(console).await?,
                &profile_id,
            );
            check_scope(
                &current,
                &origin,
                account_id,
                gateway_id,
                connection_generation,
            )?;
            ensure!(
                current["web_access"]["revision"] == expected_revision,
                "网页许可已变化，请刷新"
            );
            if !allowed {
                super::super::gateway::deny_cloud_web(console, &profile_id).await;
            }
            let id = profile_id.clone();
            spawn_blocking(move || {
                AccountStore::open(root)?.set_web_access(
                    &id,
                    connection_generation,
                    expected_revision,
                    allowed,
                )
            })
            .await??;
            super::super::gateway::clear_cloud_web_denial(console, &profile_id).await;
            Ok(selected(
                &super::super::gateway::cloud_status(console).await?,
                &profile_id,
            ))
        }
        Request::OpenWeb {
            profile_id,
            connection_generation,
            origin,
            account_id,
            gateway_id,
            expected_revision,
            web_origin,
        } => {
            let current = selected(
                &super::super::gateway::cloud_status(console).await?,
                &profile_id,
            );
            check_scope(
                &current,
                &origin,
                account_id,
                gateway_id,
                connection_generation,
            )?;
            ensure!(
                current["enabled"] == true
                    && current["web_access"]["allowed"] == true
                    && current["web_access"]["error"] == ""
                    && current["web_access"]["revision"] == expected_revision,
                "网页访问许可已变化"
            );
            let caps = capabilities(&origin).await?;
            ensure!(
                caps["web_client"]["enabled"] == true && caps["web_client"]["origin"] == web_origin,
                "云网页地址已变化"
            );
            open::that(&web_origin)?;
            Ok(json!({"opened":true}))
        }
        Request::SignupCode { origin, login } => {
            auth_request(
                &origin,
                &login,
                "/v1/auth/registration-code",
                json!({"login":login}),
            )
            .await
        }
        Request::SignupVerify {
            origin,
            login,
            verification_code,
        } => {
            ensure!(
                verification_code.len() == 6
                    && verification_code.bytes().all(|byte| byte.is_ascii_digit()),
                "验证码必须为六位数字"
            );
            auth_request(
                &origin,
                &login,
                "/v1/auth/registration-verify",
                json!({"login":login,"code":verification_code.as_str()}),
            )
            .await
        }
        Request::Register {
            origin,
            login,
            password,
            registration_token,
        } => {
            ensure!(
                (12..=1024).contains(&password.len())
                    && registration_token.len() == 43
                    && registration_token
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || b"_-".contains(&byte)),
                "注册凭据无效"
            );
            auth_request(&origin, &login, "/v1/auth/register", json!({"login":login,"password":password.as_str(),"registration_token":registration_token.as_str()})).await
        }
        Request::Forgot { origin, login } => {
            auth_request(&origin, &login, "/v1/auth/forgot", json!({"login":login})).await
        }
    }
}
async fn credential(
    root: PathBuf,
    id: String,
    generation: u64,
) -> Result<bridge_storage::cloud::GatewayCredential> {
    spawn_blocking(move || bridge_storage::cloud::gateway_credential(&root, &id, generation))
        .await?
}
fn selected(status: &Value, id: &str) -> Value {
    let mut value = status["profiles"]
        .as_array()
        .and_then(|profiles| profiles.iter().find(|profile| profile["profile_id"] == id))
        .cloned()
        .unwrap_or_else(|| json!({"configured":false,"profile_id":id}));
    value["profiles_generation"] = status["profiles_generation"].clone();
    value
}
fn check_scope(
    current: &Value,
    origin: &str,
    account: Uuid,
    gateway: Uuid,
    generation: u64,
) -> Result<()> {
    ensure!(
        current["configured"] == true
            && current["origin"] == origin
            && current["account_id"] == account.to_string()
            && current["gateway_id"] == gateway.to_string()
            && current["connection_generation"] == generation,
        "云账号身份已变化，请刷新"
    );
    Ok(())
}
fn validate_login(login: &str) -> Result<()> {
    ensure!(
        !login.is_empty() && login.len() <= 320 && !login.chars().any(char::is_control),
        "请检查账号"
    );
    Ok(())
}
async fn get(origin: &str, path: &str) -> Result<Value> {
    exact_origin(origin)?;
    Ok(serde_json::from_slice(
        &response(client()?.get(format!("{origin}{path}"))).await?,
    )?)
}
async fn post(
    origin: &str,
    path: &str,
    value: &Value,
    token: Option<&str>,
) -> Result<Zeroizing<Vec<u8>>> {
    exact_origin(origin)?;
    let mut body = Zeroizing::new(serde_json::to_vec(value)?);
    let mut request = client()?
        .post(format!("{origin}{path}"))
        .header("content-type", "application/json")
        .body(std::mem::take(&mut *body));
    if let Some(token) = token {
        request = request.bearer_auth(token);
    }
    response(request).await
}
async fn auth_request(origin: &str, login: &str, path: &str, body: Value) -> Result<Value> {
    validate_login(login)?;
    Ok(serde_json::from_slice(
        &post(origin, path, &body, None).await?,
    )?)
}
async fn capabilities(origin: &str) -> Result<Value> {
    let mut caps = get(origin, "/v1/capabilities").await?;
    if caps["web_client"]["enabled"] == true {
        let web = caps["web_client"]["origin"]
            .as_str()
            .context("云网页地址无效")?;
        exact_origin(web)?;
        let image = qrcode::QrCode::new(web)?
            .render::<qrcode::render::svg::Color>()
            .min_dimensions(320, 320)
            .build();
        caps["web_address_qr_image"] = json!(format!(
            "data:image/svg+xml;base64,{}",
            STANDARD.encode(image)
        ));
    }
    Ok(caps)
}
