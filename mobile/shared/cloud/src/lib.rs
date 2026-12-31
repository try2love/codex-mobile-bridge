//! Native-only cloud account and transport boundary. Web content cannot invoke this interface.
mod api {
    pub(crate) mod types {
        include!("types.rs");
    }
}
mod cloud_crypto;
mod diagnostics;
mod direct;
mod local_state;
#[cfg(any(test, target_env = "ohos"))]
mod sealed_vault;
mod error;
mod origin;
mod relay;
mod transport;
mod web;
mod voice;
#[cfg(feature = "speech-packs")]
mod voice_download;
#[cfg(feature = "speech-packs")]
mod voice_packs;

use anyhow::{Context, Result, bail, ensure};
use api::types::*;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    ffi::{CStr, CString, c_char, c_void},
    sync::{Arc, OnceLock, mpsc},
};
use tokio::runtime::Runtime;

#[derive(Default, Clone, Serialize, Deserialize)]
struct Vault {
    origin: String,
    account: String,
    credentials: String,
    bindings: BTreeMap<String, (RelayConnection, String)>,
    #[serde(default)]
    login: String,
    #[serde(default)]
    signed_out: bool,
    #[serde(default)]
    aliases: BTreeMap<String, String>,
    #[serde(default)]
    known: BTreeMap<String, String>,
}
impl Vault {
    async fn renew(&mut self, save: &mut impl FnMut(&Self) -> Result<()>) -> Result<()> {
        ensure!(!self.credentials.is_empty(), "请先登录云账号");
        let state = relay::credential_state(&self.credentials, &self.origin, &self.account)?;
        if let Some(consumed) = state.consumed_credentials {
            self.credentials = consumed;
            save(self)?; // Same refresh request ID on retry, including after a crash.
            self.credentials = relay::refresh(
                self.credentials.clone(),
                self.origin.clone(),
                self.account.clone(),
            )
            .await?;
            save(self)?;
        }
        Ok(())
    }
    fn device(&self, id: &str) -> Result<relay::Relay> {
        let (connection, saved) = self.bindings.get(id).context("云设备尚未登记")?;
        ensure!(
            connection.origin == self.origin
                && connection.account_id == self.account
                && connection.binding_id == id,
            "云设备身份不匹配"
        );
        let updated = relay::updated_binding_credentials(saved, &self.credentials)?;
        Ok(relay::Relay::new(connection, &updated)?)
    }
}

const OFFICIAL: &str = "https://bridge.apijr.xyz";
fn field<'a>(input: &'a Value, name: &str) -> Result<&'a str> {
    input
        .get(name)
        .and_then(Value::as_str)
        .context("请求字段无效")
}
// Installation enrollment and the encrypted pairing proof must describe the
// same device. Never take the computer alias or the user's personal device name.
fn installation_label(input: &Value) -> &str {
    let label = input["deviceModel"].as_str().unwrap_or_default().trim();
    if label.is_empty() || label.chars().any(char::is_control) || label.eq_ignore_ascii_case("unknown") {
        return if cfg!(target_os = "android") { "Android" }
            else if cfg!(target_os = "ios") { "iOS" }
            else if cfg!(target_env = "ohos") { "HarmonyOS" }
            else { "Bridge Mobile" };
    }
    &label[..label.floor_char_boundary(100)]
}
fn login_origin(input: &Value) -> Result<&str> {
    match field(input, "serverType")? {
        "official" => {
            ensure!(input.get("origin").is_none(), "官方云服务无需填写地址");
            Ok(OFFICIAL)
        }
        "custom" => {
            let value = field(input, "origin")?;
            ensure!(value.starts_with("https://"), "请输入自建服务的 HTTPS 地址");
            origin::exact_origin(value)
                .context("请输入完整的 HTTPS 源地址，不含路径、查询或片段")?;
            Ok(value)
        }
        _ => bail!("请选择云服务类型"),
    }
}
#[derive(Default, Serialize, Deserialize)]
struct Profiles {
    profiles: BTreeMap<String, Vault>,
    // Serialized only inside the platform's sealed, app-private credential store.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    device_signer: String,
    // Indexed by the gateway's stable cookie namespace, never by an IP address.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    lan_anchors: BTreeMap<String, String>,
}

impl Profiles {
    fn decode(raw: &[u8]) -> Result<Self> {
        if raw.is_empty() {
            return Ok(Self::default());
        }
        let value: Value = serde_json::from_slice(raw).context("云登录存储损坏")?;
        if value.get("profiles").is_some() {
            return Ok(serde_json::from_value(value)?);
        }
        let mut profile: Vault = serde_json::from_value(value)?;
        let mut store = Self::default();
        if !profile.credentials.is_empty() {
            profile.login = serde_json::from_str::<Value>(&profile.credentials)?["login"]
                .as_str()
                .unwrap_or("")
                .to_owned();
            store
                .profiles
                .insert(profile_id(&profile.origin, &profile.account), profile);
        }
        Ok(store)
    }
    fn list(&self) -> Vec<Value> {
        self.profiles.iter().map(|(id,p)|json!({"id":id,"label":p.label(),"login":p.login,
            "serverType":if p.origin==OFFICIAL{"official"}else{"custom"},
            "customOrigin":if p.origin==OFFICIAL{None}else{Some(&p.origin)},"signedOut":p.signed_out,
            "computers":p.known.iter().map(|(key,name)|p.aliases.get(key).unwrap_or(name)).collect::<Vec<_>>()})).collect()
    }
}
fn profile_id(origin: &str, account: &str) -> String {
    use sha2::{Digest, Sha256};
    format!(
        "{:x}",
        Sha256::digest(format!("{origin}\0{account}").as_bytes())
    )
}
impl Vault {
    fn label(&self) -> String {
        let server = if self.origin == OFFICIAL {
            "官方云服务".into()
        } else {
            self.origin.trim_start_matches("https://").to_owned()
        };
        format!("{} · {}", server, self.login)
    }
}
async fn action(
    input: Value,
    mut store: Profiles,
    save: impl Fn(&Profiles) -> Result<()> + Sync,
) -> Result<Value> {
    // VNT uses ring and native HTTPS uses aws-lc; select the host provider explicitly.
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let op = field(&input, "op")?;
    if matches!(op, "directOpen" | "directRoute" | "directCookie" | "directClose" | "directStage") {
        return direct::action(&input, &mut store, &save).await;
    }
    if op == "close" {
        web::close().await;
        return Ok(json!({}));
    }
    if op == "profiles" {
        return Ok(json!({"profiles":store.list()}));
    }
    if op == "notificationSources" {
        use sha2::{Digest, Sha256};
        let mut sources = Vec::new();
        let mut keys = std::collections::BTreeSet::new();
        let mut errors = Vec::new();
        if input["active"] != false {
            for id in store.profiles.keys().cloned().collect::<Vec<_>>() {
                let mut vault = store.profiles[&id].clone();
                if vault.signed_out { continue; }
                if let Err(error) = vault.renew(&mut |p| {
                    store.profiles.insert(id.clone(), p.clone()); save(&store)
                }).await {
                    errors.push(format!("{}: {error}", vault.label()));
                    continue;
                }
                let directory = match relay::devices(&vault.credentials, &vault.origin, &vault.account).await {
                    Ok(directory) => directory,
                    Err(error) => { errors.push(format!("{}: {error}", vault.label())); continue; }
                };
                let mut current = BTreeMap::new();
                // Current access selects the binding; local proof still pins the peer.
                // Offline computers stay registered for later subscription recovery.
                for device in directory {
                    if device.status != CloudDeviceStatus::Active || !device.access_allowed { continue; }
                    let binding = &device.binding_id;
                    let Some((peer, _)) = vault.bindings.get(binding) else { continue; };
                    if peer.gateway_id != device.gateway.id || peer.desktop_public_key != device.gateway.control_public_key || peer.origin != device.gateway.origin { continue; }
                    let Some((client, _)) = verified_client(&vault, binding)? else { continue; };
                    let archive = local_state::archive_origin(&id, peer);
                    let fingerprint = format!("{:x}", Sha256::digest(client.export()?.as_bytes()));
                    current.insert(binding.clone(), fingerprint.clone());
                    let entry = web::notification_source(id.clone(), binding.clone(), fingerprint, client).await?;
                    keys.insert((id.clone(), binding.clone()));
                    sources.push(json!({"profile":id,"binding":binding,"archiveOrigin":archive,
                        "entry":entry.url,"authority":entry.authority,"name":device_name(&vault,binding)}));
                }
                web::retain_profile_transports(&id, &current).await;
            }
        }
        web::retain_notification_sources(&keys).await;
        return Ok(json!({"sources":sources,"errors":errors}));
    }
    if op == "login" {
        let origin = login_origin(&input)?;
        let replace = input.get("replaceProfile")
            .map(|_| field(&input, "replaceProfile")).transpose()?;
        if let Some(id) = replace {
            ensure!(store.profiles.contains_key(id), "云配置已删除，请刷新");
        }
        let existing = store.profiles.values().filter(|p| p.origin == origin)
            .map(|p| p.credentials.clone()).collect();
        let reserved = store.profiles.iter()
            .filter(|(id, p)| p.origin == origin && replace.is_some_and(|old| old != id.as_str()))
            .map(|(_, p)| p.account.as_str()).collect::<Vec<_>>();
        let login = relay::login(
            origin.into(), field(&input,"login")?.into(), field(&input,"password")?.into(),
            existing, &reserved, installation_label(&input),
        ).await?;
        let id = profile_id(origin, &login.account_id);
        let old = replace.filter(|old| *old != id).and_then(|old| store.profiles.remove(old));
        let p = store.profiles.entry(id.clone()).or_default();
        p.origin = origin.into();
        p.account = login.account_id;
        p.login = login.login;
        p.credentials = login.credentials;
        p.signed_out = false;
        save(&store)?;
        let mut confirmed = true;
        if let (Some(old_id), Some(old)) = (replace, old) {
            web::close_profile(old_id).await;
            if !old.signed_out {
                confirmed = relay::account_logout(&old.credentials, &old.origin, &old.account).await.is_ok();
            }
        }
        return Ok(json!({"profile":id,"remoteConfirmed":confirmed}));
    }
    if op == "devices" {
        use futures_util::{StreamExt, stream};
        use std::sync::Mutex;
        let name = installation_label(&input);
        let selected: Vec<_> = store
            .profiles
            .iter()
            .filter(|(_, p)| !p.signed_out)
            .map(|(id, p)| (id.clone(), p.clone()))
            .collect();
        let shared = Mutex::new(store);
        let results: Vec<_> = stream::iter(selected)
            .map(|(id, p)| {
                let shared = &shared;
                let save = &save;
                async move {
                    let label = p.label();
                    let result = device_rows(&id, p, name, |p| {
                        let mut all = shared.lock().unwrap();
                        all.profiles.insert(id.clone(), p.clone());
                        save(&all)
                    })
                    .await;
                    (label, result)
                }
            })
            .buffer_unordered(3)
            .collect()
            .await;
        let mut rows = Vec::new();
        let mut errors = Vec::new();
        for (label, result) in results {
            match result {
                Ok(devices) => rows.extend(devices),
                Err(e) => errors.push(format!("{label}: {e}")),
            }
        }
        rows.sort_by_key(|v| {
            (
                v["source"].as_str().unwrap_or("").to_string(),
                v["name"].as_str().unwrap_or("").to_string(),
            )
        });
        return Ok(json!({"devices":rows,"errors":errors,"profiles":shared.lock().unwrap().list()}));
    }
    let id = field(&input, "profile")?.to_owned();
    let mut vault = store
        .profiles
        .get(&id)
        .context("云配置已删除，请刷新")?
        .clone();
    match op {
        "forgetBinding" => {
            let binding = field(&input, "binding")?;
            let gateway = field(&input, "gateway")?;
            let (peer, _) = vault.bindings.get(binding).context("云设备尚未登记")?;
            ensure!(peer.binding_id == binding && peer.gateway_id == gateway
                && peer.origin == vault.origin && peer.account_id == vault.account,
                "云设备身份不匹配");
            let archive = local_state::archive_origin(&id, peer);
            vault.bindings.remove(binding);
            vault.aliases.remove(gateway);
            store.profiles.insert(id.clone(), vault);
            // Persist first: a failed local write must leave the live binding usable.
            // This is not cloud logout or remote revocation; drafts stay on this phone.
            save(&store)?;
            web::close_binding(&id, binding).await;
            return Ok(json!({"profile":id,"binding":binding,"gateway":gateway,"archiveOrigin":archive}));
        }
        "rename" => {
            let gateway = field(&input, "gateway")?;
            ensure!(vault.known.contains_key(gateway), "电脑不属于此云配置");
            let name = field(&input, "name")?.trim();
            ensure!(
                name.chars().count() <= 80 && !name.chars().any(char::is_control),
                "电脑名称无效"
            );
            if name.is_empty() {
                vault.aliases.remove(gateway);
            } else {
                vault.aliases.insert(gateway.into(), name.into());
            }
            let display_name = vault
                .aliases
                .get(gateway)
                .unwrap_or(&vault.known[gateway])
                .clone();
            store.profiles.insert(id, vault);
            save(&store)?;
            return Ok(json!({"name":display_name}));
        }
        "logout" | "remove" => {
            web::close_profile(&id).await;
            let remote = (!vault.signed_out).then(|| vault.credentials.clone());
            let origin = vault.origin.clone();
            let account = vault.account.clone();
            if op == "remove" {
                local_state::Store::remove_profile(field(&input,"stateRoot")?,&id)?;
                store.profiles.remove(&id);
            } else {
                vault.credentials =
                    relay::signed_out_credentials(&vault.credentials, &origin, &account)?;
                vault.signed_out = true;
                for (_, encoded) in vault.bindings.values_mut() {
                    let mut secret: Value = serde_json::from_str(encoded)?;
                    secret["device_token"] = json!("");
                    *encoded = secret.to_string();
                }
                store.profiles.insert(id, vault);
            }
            save(&store)?;
            let confirmed = if let Some(raw) = remote {
                relay::account_logout(&raw, &origin, &account).await.is_ok()
            } else {
                true
            };
            return Ok(json!({"profiles":store.list(),"remoteConfirmed":confirmed}));
        }
        "open" | "verify" | "pair" | "requestPairing" => {}
        _ => bail!("未知的云操作"),
    }
    ensure!(!vault.signed_out, "请先登录此云配置");
    let mut checkpoint = |p: &Vault| {
        store.profiles.insert(id.clone(), p.clone());
        save(&store)
    };
    vault.renew(&mut checkpoint).await?;
    if op == "requestPairing" {
        let gateway = field(&input, "gateway")?;
        let mut item = relay::devices(&vault.credentials, &vault.origin, &vault.account).await?
            .into_iter().find(|d| d.gateway.id == gateway).context("同账号设备列表中找不到此电脑")?;
        ensure!(item.gateway.online, "电脑离线");
        if item.status != CloudDeviceStatus::Pending {
            let replace = input.get("replacesBinding").map(|_| field(&input, "replacesBinding")).transpose()?;
            ensure!(item.status == CloudDeviceStatus::Unpaired || replace == Some(item.binding_id.as_str()),
                "重新配对必须明确选择原绑定");
            item = relay::request_pairing(&vault.credentials, item.gateway, &vault.account, replace.map(str::to_owned)).await?;
        }
        let binding = item.binding_id.clone();
        let (_, state) = verified_device(&mut vault, item, installation_label(&input), &mut checkpoint).await?;
        return Ok(json!({"binding":binding,"status":state.status,"safety":state.safety_code}));
    }
    let binding = field(&input, "binding")?;
    if op == "pair" {
        let client = vault.device(binding)?;
        let state = client.confirm_pairing_scan(field(&input, "code")?).await?;
        vault.bindings.get_mut(binding).context("云设备尚未登记")?.1 = client.export()?;
        checkpoint(&vault)?;
        return Ok(json!({"binding":binding,"status":state.status,"safety":state.safety_code}));
    }
    if op == "open" {
        if let Some((client, safety)) = verified_client(&vault, binding)? {
            let name = device_name(&vault, binding);
            // The pinned identity selects the peer; the relay still verifies
            // the account, installation token, peer key and desktop permission.
            return open_workbench(&input, &id, &vault, binding, client, &safety, name).await;
        }
    }
    let devices = relay::devices(&vault.credentials, &vault.origin, &vault.account).await?;
    let item = devices.into_iter().find(|d| d.binding_id == binding).context("同账号设备列表中找不到此电脑")?;
    let (client, state) = verified_device(&mut vault, item, installation_label(&input), &mut checkpoint).await?;
    if op == "verify" || state.status != "active" {
        return Ok(json!({"status":state.status,"safety":state.safety_code}));
    }
    let name = device_name(&vault, binding);
    open_workbench(&input, &id, &vault, binding, client, &state.safety_code, name).await
}

async fn open_workbench(input: &Value, id: &str, vault: &Vault, binding: &str,
    client: Arc<relay::Relay>, safety: &str, name: Option<&String>) -> Result<Value> {
    use sha2::{Digest, Sha256};
    let fingerprint = format!("{:x}", Sha256::digest(client.export()?.as_bytes()));
    let client = web::prepare_transport(id, binding, &fingerprint, client).await;
    let result = async {
        let peer = &vault.bindings[binding].0;
        let archive_origin = local_state::archive_origin(id, peer);
        let entry = web::open(id.into(), binding.into(), fingerprint.clone(), client,
            local_state::Store::open(field(input, "stateRoot")?, id, peer)?).await?;
        Ok(json!({"status":"active","entry":entry.url,"authority":entry.authority,
            "archiveOrigin":archive_origin,"safety":safety,"name":name}))
    }.await;
    if result.is_err() { web::retire_unused_transport(id, binding, &fingerprint).await; }
    result
}

fn verified_client(vault: &Vault, binding: &str) -> Result<Option<(Arc<relay::Relay>, String)>> {
    if !vault.bindings.contains_key(binding) {
        return Ok(None);
    }
    let client = Arc::new(vault.device(binding)?);
    let safety = client.saved_safety_code()?;
    Ok((!safety.is_empty()).then_some((client, safety)))
}

fn device_name<'a>(vault: &'a Vault, binding: &str) -> Option<&'a String> {
    let gateway = &vault.bindings.get(binding)?.0.gateway_id;
    vault.aliases.get(gateway).or_else(|| vault.known.get(gateway))
}

async fn device_rows(
    id: &str,
    mut vault: Vault,
    name: &str,
    mut save: impl FnMut(&Vault) -> Result<()>,
) -> Result<Vec<Value>> {
    vault.renew(&mut save).await?;
    let devices = relay::devices(&vault.credentials, &vault.origin, &vault.account).await?;
    let known = devices
        .iter()
        .map(|d| (d.gateway.id.clone(), d.gateway.name.clone()))
        .collect();
    if vault.known != known {
        vault.known = known;
        save(&vault)?;
    }
    let mut rows = Vec::new();
    for item in devices {
        let mut row = serde_json::to_value(&item)?;
        row["profile"] = json!(id);
        row["source"] = json!(vault.label());
        row["sourceKind"]=json!(if vault.origin==OFFICIAL{"official"}else{"custom"});
        row["sourceLogin"]=json!(vault.login);
        row["customOrigin"]=json!(if vault.origin==OFFICIAL{None}else{Some(&vault.origin)});
        row["name"] = json!(
            vault
                .aliases
                .get(&item.gateway.id)
                .unwrap_or(&item.gateway.name)
        );
        if verified_client(&vault, &item.binding_id)?.is_some() {
            row["archiveOrigin"] = json!(local_state::archive_origin(id, &vault.bindings[&item.binding_id].0));
        }
        if item.gateway.online && item.status == CloudDeviceStatus::Pending {
            match verified_device(&mut vault, item, name, &mut save).await {
                Ok((_, state)) => row["safety"] = json!(state.safety_code),
                Err(e) => row["proofError"] = json!(e.to_string()),
            }
        }
        rows.push(row);
    }
    Ok(rows)
}

async fn verified_device(
    vault: &mut Vault,
    item: CloudDiscoveredDevice,
    name: &str,
    save: &mut impl FnMut(&Vault) -> Result<()>,
) -> Result<(Arc<relay::Relay>, RelayPairingState)> {
    let id = item.binding_id.clone();
    ensure!(
        item.status != CloudDeviceStatus::Revoked && item.status != CloudDeviceStatus::Disabled && item.status != CloudDeviceStatus::Unpaired,
        "电脑已关闭手机访问"
    );
    ensure!(item.gateway.online, "电脑离线");
    if let Some((conn, _)) = vault.bindings.get(&id) {
        ensure!(
            conn.gateway_id == item.gateway.id
                && conn.desktop_public_key == item.gateway.control_public_key
                && conn.origin == item.gateway.origin,
            "电脑身份已变化"
        );
    } else {
        let enrolled = relay::prepare_discovery(item, &vault.credentials, name.into())?;
        let conn = enrolled.computer.relay.context("缺少云绑定")?;
        vault
            .bindings
            .insert(id.clone(), (conn, enrolled.binding_credentials));
        save(vault)?;
    }
    let client = Arc::new(vault.device(&id)?);
    let state = client.pairing_state().await?;
    let exported = client.export()?;
    if vault.bindings[&id].1 != exported {
        vault.bindings.get_mut(&id).unwrap().1 = exported;
        save(vault)?;
    }
    Ok((client, state))
}
static RUNTIME: OnceLock<Runtime> = OnceLock::new();
type Save = extern "C" fn(*const c_char, *mut c_void) -> i32;

/// Socket invalidation never reads or writes the vault and must not wait behind
/// an account/directory request on the mobile controller's serialized queue.
#[unsafe(no_mangle)]
pub extern "C" fn cmb_cloud_diagnostics_enable(enabled: i32) { diagnostics::enable(enabled != 0); }
#[unsafe(no_mangle)]
pub extern "C" fn cmb_cloud_diagnostics() -> *mut c_char {
    CString::new(diagnostics::snapshot()).unwrap().into_raw()
}

#[unsafe(no_mangle)]
pub extern "C" fn cmb_cloud_network_changed() {
    if let Some(rt) = RUNTIME.get() {
        rt.spawn(web::network_changed());
    }
}


/// Called only on the mobile controller's serialized background queue.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cmb_cloud_call(
    req: *const c_char,
    state: *const c_char,
    persist: Save,
    context: *mut c_void,
) -> *mut c_char {
    let run = || -> Result<Value> {
        ensure!(!req.is_null() && !state.is_null(), "缺少云命令");
        let input = serde_json::from_slice(unsafe { CStr::from_ptr(req) }.to_bytes())?;
        let raw = unsafe { CStr::from_ptr(state) }.to_bytes();
        let vault = Profiles::decode(raw)?;
        // Network futures, including TLS/Noise handshakes, are large in debug builds.
        // The iOS GCD caller has a 544 KiB stack. Poll only on our runtime; perform
        // vault writes on the caller so Android JNI local references stay thread-bound.
        let rt = RUNTIME.get_or_init(|| {
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .thread_stack_size(4 * 1024 * 1024)
                .enable_all()
                .build()
                .expect("cloud runtime")
        });
        enum Event {
            Save(CString, mpsc::SyncSender<bool>),
            Done(Result<Value>),
        }
        let (events, inbox) = mpsc::channel();
        rt.spawn(async move {
            let result = action(input, vault, |v| {
                let value = CString::new(serde_json::to_vec(v)?)?;
                let (ack, saved) = mpsc::sync_channel(1);
                events
                    .send(Event::Save(value, ack))
                    .map_err(|_| anyhow::anyhow!("云操作已取消"))?;
                ensure!(saved.recv().unwrap_or(false), "无法安全保存云登录");
                Ok(())
            })
            .await;
            let _ = events.send(Event::Done(result));
        });
        loop {
            match inbox.recv().context("云操作中断")? {
                Event::Save(value, ack) => {
                    let _ = ack.send(persist(value.as_ptr(), context) == 1);
                }
                Event::Done(result) => return result,
            }
        }
    };
    let answer = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(run)) {
        Ok(Ok(value)) => json!({"ok":true,"result":value}),
        Ok(Err(e)) => json!({"ok":false,"error":e.to_string()}),
        Err(_) => json!({"ok":false,"error":"云连接中断"}),
    };
    CString::new(answer.to_string()).unwrap().into_raw()
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cmb_cloud_free(value: *mut c_char) {
    if !value.is_null() {
        drop(unsafe { CString::from_raw(value) });
    }
}

#[cfg(target_os = "android")]
mod android_tls;

#[cfg(test)]
pub(crate) fn fixture_root() -> std::path::PathBuf {
    std::env::var_os("CMB_CLOUD_TEST_ROOT").map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../.tmp/mobile-cloud-tests"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn enrollment_and_pairing_use_only_a_bounded_device_model() {
        assert_eq!(installation_label(&json!({"deviceModel":"  Pixel 9 ", "name":"My computer"})), "Pixel 9");
        let fallback = installation_label(&json!({})).to_owned();
        for invalid in ["", " unknown ", "a\nb"] {
            assert_eq!(installation_label(&json!({"deviceModel":invalid,"name":"private name"})), fallback);
        }
        assert_eq!(installation_label(&json!({"deviceModel":"机".repeat(50)})), "机".repeat(33));
    }
    #[test]
    fn server_type_owns_destination() {
        assert_eq!(
            login_origin(&json!({"serverType":"official"})).unwrap(),
            OFFICIAL
        );
        assert!(
            login_origin(&json!({"serverType":"official","origin":"https://other.test"})).is_err()
        );
        assert_eq!(
            login_origin(&json!({"serverType":"custom","origin":"https://relay.example.test"}))
                .unwrap(),
            "https://relay.example.test"
        );
        for origin in [
            "",
            "http://relay.example.test",
            "https://relay.example.test/path",
            "https://a:b@relay.example.test",
        ] {
            assert!(login_origin(&json!({"serverType":"custom","origin":origin})).is_err());
        }
    }
}

#[cfg(test)]
mod profiles_tests {
    use super::*;

    fn profile(origin: &str, account: &str) -> Vault {
        Vault {
            origin: origin.into(),
            account: account.into(),
            login: "fixture".into(),
            signed_out: true,
            known: BTreeMap::from([("computer".into(), "Desktop".into())]),
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn rename_and_remove_target_only_the_selected_configuration() {
        let _network_scope = crate::web::fixture_scope().lock().await;
        let mut store = Profiles::default();
        let first = profile_id(OFFICIAL, "same");
        let second = profile_id("https://example.invalid", "same");
        let third = profile_id(OFFICIAL, "different");
        store
            .profiles
            .insert(first.clone(), profile(OFFICIAL, "same"));
        store
            .profiles
            .insert(second.clone(), profile("https://example.invalid", "same"));
        store
            .profiles
            .insert(third.clone(), profile(OFFICIAL, "different"));
        let persisted = std::sync::Mutex::new(Vec::new());
        let save = |s: &Profiles| {
            *persisted.lock().unwrap() = serde_json::to_vec(s)?;
            Ok(())
        };
        action(
            json!({"op":"rename","profile":first,"gateway":"computer","name":"My Mac"}),
            store,
            save,
        )
        .await
        .unwrap();
        let store = Profiles::decode(&persisted.lock().unwrap()).unwrap();
        assert_eq!(store.profiles[&first].aliases["computer"], "My Mac");
        assert!(
            store.profiles[&second].aliases.is_empty() && store.profiles[&third].aliases.is_empty()
        );
        let public = serde_json::to_string(&store.list()).unwrap();
        assert!(!public.contains(OFFICIAL) && !public.contains("credentials"));
        action(json!({"op":"remove","profile":second,"stateRoot":fixture_root().join("profile-removal-fixture")}), store, save)
            .await
            .unwrap();
        let store = Profiles::decode(&persisted.lock().unwrap()).unwrap();
        assert_eq!(store.profiles.len(), 2);
        assert_eq!(store.profiles[&first].aliases["computer"], "My Mac");
        assert!(store.profiles.contains_key(&third));
    }
    #[test]
    fn migrating_the_single_account_keeps_its_identity_and_credentials() {
        let legacy = json!({"origin":OFFICIAL,"account":"native-id","credentials":"{\"login\":\"fixture\"}","bindings":{}});
        let store = Profiles::decode(&serde_json::to_vec(&legacy).unwrap()).unwrap();
        let original = &store.profiles[&profile_id(OFFICIAL, "native-id")];
        assert_eq!(original.credentials, legacy["credentials"]);
        assert_eq!(original.login, "fixture");
        assert!(!original.signed_out);
    }
}

#[cfg(test)]
mod verified_open_tests {
    use super::*;
    use base64::{Engine,engine::general_purpose::STANDARD};
    use std::io::{Read,Write};
    use std::net::TcpListener;
    use std::time::{SystemTime,UNIX_EPOCH};

    #[tokio::test]
    async fn verified_open_serves_local_page_but_auth_still_honors_remote_denial() {
        let _scope = web::fixture_scope().lock().await;
        let listener=TcpListener::bind(("127.0.0.1",0)).unwrap();
        let origin=format!("http://{}",listener.local_addr().unwrap());
        let remote=std::thread::spawn(move||{
            let mut target=String::new();
            // The explicit open warms the connection; the API must still fail closed if it retries.
            for _ in 0..2 {
            let (mut stream,_)=listener.accept().unwrap();
            stream.set_read_timeout(Some(std::time::Duration::from_secs(4))).unwrap();
            let mut headers=Vec::new();
            let mut byte=[0;1];
            while !headers.ends_with(b"\r\n\r\n") && headers.len()<8192 {
                stream.read_exact(&mut byte).unwrap();headers.push(byte[0]);
            }
            let length: usize = String::from_utf8_lossy(&headers).lines().find_map(|line|
                line.split_once(':').filter(|(name,_)| name.eq_ignore_ascii_case("content-length"))
                    .map(|(_,value)| value.trim().parse().unwrap())).unwrap_or(0);
            stream.read_exact(&mut vec![0; length]).unwrap();
            let body = r#"{"code":"access_denied"}"#;
            stream.write_all(format!("HTTP/1.1 403 Forbidden\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).as_bytes()).unwrap();
            target=String::from_utf8(headers).unwrap().lines().next().unwrap().to_string();
            }
            target
        });
        let account=uuid::Uuid::new_v4().to_string();
        let installation=uuid::Uuid::new_v4().to_string();
        let gateway=uuid::Uuid::new_v4();let binding=uuid::Uuid::new_v4();
        let device_token="t".repeat(43);
        let private=[7;32];let mobile=cloud_crypto::public_key(&private).unwrap();
        let desktop=cloud_crypto::public_key(&[9;32]).unwrap();
        let preview=cloud_crypto::public_key(&[5;32]).unwrap();let desktop_preview=cloud_crypto::public_key(&[4;32]).unwrap();
        let safety=cloud_crypto::pairing_safety_code(&origin,gateway,binding,&private,&desktop,&desktop,&mobile,&desktop_preview,&preview).unwrap();
        let connection=RelayConnection{origin:origin.clone(),account_id:account.clone(),gateway_id:gateway.to_string(),binding_id:binding.to_string(),desktop_public_key:STANDARD.encode(desktop)};
        let raw=json!({"origin":origin,"account_id":account,"login":"fixture","access_token":"a".repeat(43),"refresh_token":"r".repeat(43),
            "access_deadline":SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs()+3600,"installation_id":installation,
            "control_private":STANDARD.encode(private),"device_token":device_token}).to_string();
        let saved=json!({"connection":connection,"installation_id":installation,"device_token":device_token,
            "control_private":STANDARD.encode(private),"control_public":STANDARD.encode(mobile),"preview_private":STANDARD.encode([5;32]),
            "preview_public":STANDARD.encode(preview),"desktop_preview_public":STANDARD.encode(desktop_preview),"device_name":"fixture","pairing_code":safety}).to_string();
        let vault=Vault{origin:origin.clone(),account:account.clone(),credentials:raw,bindings:BTreeMap::from([(binding.to_string(),(connection,saved))]),..Default::default()};
        let profile=profile_id(&origin,&account);
        let store=Profiles{profiles:BTreeMap::from([(profile.clone(),vault)]),..Default::default()};
        let root = fixture_root().join(format!("denied-open-{}", uuid::Uuid::new_v4()));
        let result=action(json!({"op":"open","profile":profile,"binding":binding.to_string(),"name":"fixture","stateRoot":root}),store,|_|panic!("unexpected mutation")).await.unwrap();
        let base=result["entry"].as_str().unwrap().split('#').next().unwrap();
        let client=reqwest::Client::builder().no_proxy().build().unwrap();
        assert_eq!(client.get(base).send().await.unwrap().status(),200);
        let denied=client.get(format!("{base}api/auth")).header("X-CMB-Cloud-View",result["authority"].as_str().unwrap()).send().await.unwrap();
        assert_eq!(denied.status(),403);
        assert!(denied.json::<Value>().await.unwrap()["error"].is_string());
        assert_eq!(remote.join().unwrap(),format!("POST /v1/transport/mobile/{binding} HTTP/1.1"));
        web::close_profile(&profile).await;

    }
}

#[cfg(test)]
mod profile_edit_tests {
    use super::*;

    #[tokio::test]
    async fn a_removed_edit_target_fails_before_login_or_vault_write() {
        let result = action(
            json!({"op":"login","serverType":"official","login":"fixture","password":"fixture",
                   "replaceProfile":"no-longer-here"}),
            Profiles::default(),
            |_| panic!("edit target absent; must not persist"),
        ).await;
        assert!(result.unwrap_err().to_string().contains("配置已删除"));
    }

    #[tokio::test]
    async fn changing_to_an_existing_account_rejects_before_installation_enrollment() {
        let _network_scope = crate::web::fixture_scope().lock().await;
        use std::io::{Read,Write};
        use std::time::Duration;

        let listener = std::net::TcpListener::bind(("127.0.0.1",0)).unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let account = uuid::Uuid::new_v4().to_string();
        let expected_account = account.clone();
        let server = std::thread::spawn(move ||{
            let mut paths = Vec::new();
            for _ in 0..3 {
                let (mut stream, _) = listener.accept().unwrap();
                stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
                let mut header = Vec::new();
                while !header.ends_with(b"\r\n\r\n") && header.len() < 8192 {
                    let mut byte=[0;1];stream.read_exact(&mut byte).unwrap();header.push(byte[0]);
                }
                let header = String::from_utf8(header).unwrap();
                let path = header.split_whitespace().nth(1).unwrap();
                let length = header.lines().find_map(|line|line.to_ascii_lowercase().strip_prefix("content-length: ")
                    .and_then(|v| v.parse::<usize>().ok())).unwrap_or(0);
                stream.read_exact(&mut vec![0;length]).unwrap();
                let body = match path {
                    "/v1/capabilities" => json!({"control_noise":"Noise_KK_25519_ChaChaPoly_BLAKE2s",
                        "preview_noise":"Noise_K_25519_ChaChaPoly_BLAKE2s","transport":{"protocol":"vnt-v1","control":"bridge-control-v1"}}),
                    "/v1/auth/login" => json!({"account":{"id":expected_account,"login":"fixture"},"access_token":"fixture-only"}),
                    "/v1/auth/logout" => json!({}),
                    _ => panic!("unexpected cloud endpoint: {path}"),
                }.to_string();
                paths.push(path.to_string());
                write!(stream,"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",body.len(),body).unwrap();
            }
            paths
        });
        let result = relay::login(origin, "fixture".into(), "fixture".into(), Vec::new(), &[&account], "Test model").await;
        assert!(result.unwrap_err().to_string().contains("已有独立配置"));
        assert_eq!(server.join().unwrap(),["/v1/capabilities","/v1/auth/login","/v1/auth/logout"]);
    }
}

#[cfg(test)]
mod logout_tests {
    use super::*;
    use std::io::{Read, Write};
    use std::sync::{Mutex, atomic::{AtomicBool, Ordering}};

    #[tokio::test]
    async fn logout_saves_local_credential_cleanup_before_an_unconfirmed_remote_result() {
        let _network_scope = crate::web::fixture_scope().lock().await;
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let saved = Arc::new(AtomicBool::new(false)); let observed = saved.clone();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream.set_read_timeout(Some(std::time::Duration::from_secs(5))).unwrap();
            let mut header = Vec::new();
            while !header.ends_with(b"\r\n\r\n") { let mut byte=[0]; stream.read_exact(&mut byte).unwrap(); header.push(byte[0]); }
            assert!(observed.load(Ordering::Acquire));
            assert!(String::from_utf8(header).unwrap().starts_with("POST /v1/auth/logout HTTP/1.1"));
            stream.write_all(b"HTTP/1.1 503 Service Unavailable\r\nContent-Type: application/json\r\nContent-Length: 18\r\nConnection: close\r\n\r\n{\"code\":\"offline\"}").unwrap();
        });
        let account = uuid::Uuid::new_v4().to_string(); let id = profile_id(&origin, &account);
        let peer = RelayConnection { origin:origin.clone(), account_id:account.clone(), gateway_id:uuid::Uuid::new_v4().to_string(),
            binding_id:uuid::Uuid::new_v4().to_string(), desktop_public_key:"fixture-key".into() };
        let credentials = json!({"origin":origin,"account_id":account,"login":"fixture","access_token":"a".repeat(43),
            "refresh_token":"r".repeat(43),"access_deadline":1,"installation_id":uuid::Uuid::new_v4(),
            "control_private":"retained-installation-key","device_token":"d".repeat(43)}).to_string();
        let vault = Vault { origin:origin.clone(), account:account.clone(), credentials,
            bindings:BTreeMap::from([(peer.binding_id.clone(), (peer.clone(), json!({"device_token":"d".repeat(43)}).to_string()))]),
            aliases:BTreeMap::from([(peer.gateway_id.clone(),"My desktop".into())]), ..Default::default() };
        let root = fixture_root().join(format!("logout-{}",uuid::Uuid::new_v4()));
        let drafts = local_state::Store::open(root.to_str().unwrap(), &id, &peer).unwrap();
        let key = "composer-v1:draft:[\"gateway\",\"codex\",\"account\",\"local\",\"thread\"]";
        drafts.apply(json!({"key":key,"value":"unsent"}).to_string().as_bytes()).unwrap();
        let other = "another-profile".to_owned();
        let store = Profiles { profiles:BTreeMap::from([(id.clone(),vault), (other.clone(),Vault {signed_out:true,..Default::default()})]), ..Default::default() };
        let persisted = Mutex::new(Vec::new());
        let result = action(json!({"op":"logout","profile":id}),store,|state| {
            *persisted.lock().unwrap() = serde_json::to_vec(state)?; saved.store(true,Ordering::Release); Ok(())
        }).await.unwrap();
        server.join().unwrap(); assert_eq!(result["remoteConfirmed"],false);
        let store = Profiles::decode(&persisted.lock().unwrap()).unwrap(); let vault=&store.profiles[&id];
        assert!(vault.signed_out && store.profiles.contains_key(&other));
        let credentials:Value=serde_json::from_str(&vault.credentials).unwrap();
        for name in ["access_token","refresh_token","device_token"] { assert_eq!(credentials[name],""); }
        assert_eq!(credentials["control_private"],"retained-installation-key");
        assert_eq!(vault.aliases[&peer.gateway_id],"My desktop");
        assert_eq!(serde_json::from_str::<Value>(&vault.bindings[&peer.binding_id].1).unwrap()["device_token"],"");
        assert_eq!(drafts.snapshot().unwrap()[key],"unsent");
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[cfg(test)]
mod relay_coexistence_tests;

#[cfg(test)]
mod forget_binding_tests {
    use super::*;
    use std::sync::Mutex;

    fn fixture() -> (Profiles, String, RelayConnection) {
        let profile = profile_id(OFFICIAL, "account-a");
        let peer = RelayConnection { origin: OFFICIAL.into(), account_id: "account-a".into(),
            gateway_id: "desktop-a".into(), binding_id: "binding-a".into(), desktop_public_key: "fixture-key".into() };
        let mut other = peer.clone(); other.gateway_id = "desktop-b".into(); other.binding_id = "binding-b".into();
        // Deliberately unusable credentials: forgetting must never renew or call the cloud.
        let vault = Vault { origin: OFFICIAL.into(), account: "account-a".into(), credentials: "offline-fixture".into(),
            bindings: BTreeMap::from([(peer.binding_id.clone(), (peer.clone(), "pairing-key-a".into())),
                                     (other.binding_id.clone(), (other, "pairing-key-b".into()))]),
            aliases: BTreeMap::from([("desktop-a".into(), "Alias A".into()), ("desktop-b".into(), "Alias B".into())]),
            known: BTreeMap::from([("desktop-a".into(), "Desktop A".into()), ("desktop-b".into(), "Desktop B".into())]),
            ..Default::default() };
        let mut another = vault.clone(); another.account = "account-b".into();
        for (peer, _) in another.bindings.values_mut() { peer.account_id = another.account.clone(); }
        (Profiles { profiles: BTreeMap::from([(profile.clone(), vault),
            (profile_id(OFFICIAL, "account-b"), another)]), ..Default::default() }, profile, peer)
    }

    #[tokio::test]
    async fn forgetting_one_binding_is_local_and_keeps_other_devices_accounts_and_drafts() {
        let _scope = crate::web::fixture_scope().lock().await;
        let (store, profile, peer) = fixture();
        let other_profile = profile_id(OFFICIAL, "account-b");
        let other_before = serde_json::to_value(&store.profiles[&other_profile]).unwrap();
        let other_binding = store.profiles[&profile].bindings["binding-b"].clone();
        let root = fixture_root().join(format!("forget-binding-{}", uuid::Uuid::new_v4()));
        let drafts = local_state::Store::open(root.to_str().unwrap(), &profile, &peer).unwrap();
        let key = "composer-v1:draft:[\"gateway\",\"codex\",\"account\",\"local\",\"thread\"]";
        drafts.apply(json!({"key":key,"value":"unsent"}).to_string().as_bytes()).unwrap();
        let saved = Mutex::new(Vec::new());
        let result = action(json!({"op":"forgetBinding","profile":profile,"gateway":peer.gateway_id,"binding":peer.binding_id}), store,
            |state| { *saved.lock().unwrap() = serde_json::to_vec(state)?; Ok(()) }).await.unwrap();
        let saved = Profiles::decode(&saved.lock().unwrap()).unwrap();
        let selected = &saved.profiles[&profile];
        assert!(!selected.bindings.contains_key(&peer.binding_id));
        assert_eq!(serde_json::to_value(&selected.bindings["binding-b"]).unwrap(), serde_json::to_value(other_binding).unwrap());
        assert_eq!(serde_json::to_value(&saved.profiles[&other_profile]).unwrap(), other_before);
        assert_eq!(selected.credentials, "offline-fixture"); assert!(!selected.signed_out);
        assert!(!selected.aliases.contains_key("desktop-a")); assert_eq!(selected.aliases["desktop-b"], "Alias B");
        assert!(selected.known.contains_key("desktop-a"));
        assert_eq!(result["archiveOrigin"], local_state::archive_origin(&profile, &peer));
        assert_eq!(drafts.snapshot().unwrap()[key], "unsent");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn forgetting_rejects_wrong_profile_gateway_or_binding_without_a_write() {
        for (field_name, value) in [("profile", "absent"), ("gateway", "desktop-b"), ("binding", "absent")] {
            let (store, profile, peer) = fixture();
            let mut input = json!({"op":"forgetBinding","profile":profile,"gateway":peer.gateway_id,"binding":peer.binding_id});
            input[field_name] = json!(value);
            assert!(action(input, store, |_| panic!("identity mismatch must not persist")).await.is_err());
        }
        let (mut store, profile, peer) = fixture();
        store.profiles.get_mut(&profile).unwrap().bindings.get_mut(&peer.binding_id).unwrap().0.account_id = "another-account".into();
        assert!(action(json!({"op":"forgetBinding","profile":profile,"gateway":peer.gateway_id,"binding":peer.binding_id}), store,
            |_| panic!("binding provenance mismatch must not persist")).await.is_err());
    }

    #[tokio::test]
    async fn forgetting_reports_local_write_failure_instead_of_success() {
        let (store, profile, peer) = fixture();
        let original = serde_json::to_vec(&store).unwrap();
        let result = action(json!({"op":"forgetBinding","profile":profile,"gateway":peer.gateway_id,"binding":peer.binding_id}), store,
            |_| bail!("fixture write failed")).await;
        assert_eq!(result.unwrap_err().to_string(), "fixture write failed");
        assert!(Profiles::decode(&original).unwrap().profiles[&profile].bindings.contains_key(&peer.binding_id));
    }
}
