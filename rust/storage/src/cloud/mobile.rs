use super::{AccountStore, Profile, directory_identity, verify_directory};
use crate::registration_file::{read_registration_file, verify_directory_after_write};
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::Path;
use uuid::Uuid;

#[derive(Clone, Deserialize, Serialize)]
pub struct MobileBinding {
    pub id: Uuid,
    pub gateway_id: Uuid,
    pub installation_id: Uuid,
    pub gateway_public_key: String,
    pub mobile_public_key: String,
    pub status: String,
    pub access_revision: u64,
    #[serde(default)]
    pub device_revoked: bool,
    #[serde(default)]
    pub device_name: String,
    #[serde(default)]
    pub mobile_online: bool,
    #[serde(default)]
    pub replaces_binding_id: String,
}
impl MobileBinding {
    pub fn validate(&self, gateway: Uuid) -> Result<()> {
        ensure!(
            !self.id.is_nil()
                && !self.installation_id.is_nil()
                && self.gateway_id == gateway
                && self.access_revision < (1_u64 << 53)
                && matches!(
                    self.status.as_str(),
                    "pending" | "active" | "disabled" | "revoked"
                ),
            "云设备目录身份无效"
        );
        for key in [&self.gateway_public_key, &self.mobile_public_key] {
            let key = STANDARD.decode(key)?;
            ensure!(
                key.len() == 32 && key.iter().any(|byte| *byte != 0),
                "云设备公钥无效"
            );
        }
        if !self.replaces_binding_id.is_empty() {
            let other = Uuid::parse_str(&self.replaces_binding_id)?;
            ensure!(
                !other.is_nil()
                    && other != self.id
                    && other.to_string() == self.replaces_binding_id,
                "设备替换身份无效"
            );
        }
        Ok(())
    }
}
fn read(root: &Path, name: &str) -> Result<Value> {
    let bytes = read_registration_file(&root.join(name), 1024 * 1024)?;
    let value: Value = match bytes {
        Some(bytes) => serde_json::from_slice(&bytes)?,
        None => json!({}),
    };
    ensure!(value.is_object(), "云设备本机登记无效");
    Ok(value)
}
fn now() -> u64 {
    time::OffsetDateTime::now_utc().unix_timestamp().max(0) as u64
}
fn scope(id: &str, profile: &Profile) -> String {
    format!("{id}:{}", profile.config.gateway_id)
}
impl AccountStore {
    pub fn begin_mobile_scan(
        &self,
        id: &str,
        generation: u64,
        binding: &MobileBinding,
    ) -> Result<Option<(String, u64)>> {
        let profile = self.checked_binding(id, generation, binding)?;
        let key = scope(id, &profile);
        let target = binding.id.to_string();
        let mut proofs = read(&self.root, "cloud-device-proofs.json")?;
        let proof = &mut proofs[&key][&target];
        ensure!(
            proof.is_object()
                && proof["expires_at"]
                    .as_f64()
                    .is_some_and(|deadline| deadline > now() as f64),
            "配对证明已过期"
        );
        if proof["auto_confirm_started"] == true {
            return Ok(None);
        }
        proof["scan_verified"] = json!(true);
        proof["auto_confirm_started"] = json!(true);
        self.write_mobile("cloud-device-proofs.json", &proofs)?;
        self.begin_mobile_access(id, generation, binding, true, binding.access_revision, true)
            .map(Some)
    }
    pub fn mobile_pairing(
        &self,
        id: &str,
        generation: u64,
        binding: Uuid,
    ) -> Result<Option<Value>> {
        let profile = self.profile(id, generation)?;
        let proofs = read(&self.root, "cloud-device-proofs.json")?;
        let proof = &proofs[scope(id, &profile)][binding.to_string()];
        if !proof["expires_at"]
            .as_f64()
            .is_some_and(|deadline| deadline > now() as f64)
        {
            return Ok(None);
        }
        Ok(Some(proof.clone()))
    }
    fn write_mobile(&self, name: &str, value: &Value) -> Result<()> {
        let identity = verify_directory_after_write(&self.root, self.identity)?;
        let bytes = serde_json::to_vec_pretty(value)?;
        ensure!(bytes.len() <= 1024 * 1024, "云设备登记超过上限");
        crate::replace(&self.root.join(name), &bytes)?;
        verify_directory_after_write(&self.root, identity)?;
        Ok(())
    }
    fn checked_binding(
        &self,
        id: &str,
        generation: u64,
        binding: &MobileBinding,
    ) -> Result<Profile> {
        let profile = self.profile(id, generation)?;
        ensure!(
            profile.connection_enabled && !profile.enrollment_pending,
            "云连接已关闭"
        );
        binding.validate(Uuid::parse_str(&profile.config.gateway_id)?)?;
        ensure!(
            !binding.device_revoked && binding.status != "revoked",
            "设备已撤销"
        );
        Ok(profile)
    }
    pub fn mobile_proof(
        &self,
        id: &str,
        generation: u64,
        binding: &MobileBinding,
        preview: &str,
        name: &str,
        safety: &str,
    ) -> Result<Value> {
        let profile = self.checked_binding(id, generation, binding)?;
        ensure!(
            binding.status == "pending"
                && !name.is_empty()
                && name.len() <= 100
                && !name.chars().any(char::is_control),
            "配对设备信息无效"
        );
        let decoded = STANDARD.decode(preview)?;
        ensure!(
            decoded.len() == 32 && decoded.iter().any(|byte| *byte != 0),
            "预览公钥无效"
        );
        let key = scope(id, &profile);
        let target = binding.id.to_string();
        let mut proofs = read(&self.root, "cloud-device-proofs.json")?;
        if proofs.get(&key).is_none() {
            proofs[&key] = json!({});
        }
        let entries = proofs[&key].as_object_mut().context("配对凭据无效")?;
        entries.retain(|_, proof| {
            proof["expires_at"]
                .as_f64()
                .is_some_and(|deadline| deadline > now() as f64)
        });
        let pins = read(&self.root, "cloud-bindings.json")?;
        let pin = &pins[id][&target];
        if pin.is_object() {
            ensure!(
                pin["gateway_id"] == profile.config.gateway_id
                    && pin["mobile_public_key"] == binding.mobile_public_key
                    && pin["preview_public_key"] == preview,
                "已配对设备身份已变化"
            );
        }
        let proof = if let Some(previous) = entries.get(&target) {
            ensure!(
                previous["installation_id"] == binding.installation_id.to_string()
                    && previous["mobile_public_key"] == binding.mobile_public_key
                    && previous["preview_public_key"] == preview
                    && previous["safety_code"] == safety
                    && previous["replaces_binding_id"] == binding.replaces_binding_id,
                "配对证明身份已变化"
            );
            previous.clone()
        } else {
            ensure!(entries.len() < 200, "待配对设备超过上限");
            json!({"binding_id":binding.id,"installation_id":binding.installation_id,"device_name":name,"mobile_public_key":binding.mobile_public_key,
                "preview_public_key":preview,"safety_code":safety,"replaces_binding_id":binding.replaces_binding_id,
                "scan_token":hex::encode(rand::random::<[u8;16]>()),"scan_verified":false,"expires_at":now()+600})
        };
        entries.insert(target, proof.clone());
        self.write_mobile("cloud-device-proofs.json", &proofs)?;
        Ok(proof)
    }
    pub fn mobile_directory(
        &self,
        id: &str,
        generation: u64,
        bindings: &[MobileBinding],
    ) -> Result<Value> {
        let profile = self.profile(id, generation)?;
        let key = scope(id, &profile);
        let pins = read(&self.root, "cloud-bindings.json")?;
        let proofs = read(&self.root, "cloud-device-proofs.json")?;
        let access = read(&self.root, "cloud-access.json")?;
        let mut devices = Vec::new();
        let mut seen = std::collections::HashSet::new();
        ensure!(bindings.len() <= 200, "设备目录超过上限");
        for binding in bindings {
            binding.validate(Uuid::parse_str(&profile.config.gateway_id)?)?;
            ensure!(seen.insert(binding.id), "设备目录存在重复身份");
            let target = binding.id.to_string();
            let pin = &pins[id][&target];
            let proof = &proofs[&key][&target];
            let local = &access[&key][&target];
            let trusted = pin.is_object()
                && pin["gateway_id"] == profile.config.gateway_id
                && pin["mobile_public_key"] == binding.mobile_public_key;
            let verified = proof["installation_id"] == binding.installation_id.to_string()
                && proof["mobile_public_key"] == binding.mobile_public_key
                && proof["expires_at"]
                    .as_f64()
                    .is_some_and(|deadline| deadline > now() as f64)
                && binding.status == "pending"
                && !binding.device_revoked;
            let allowed = trusted
                && local["allowed"] == true
                && local["sync_state"] == "confirmed"
                && local["remote_revision"] == binding.access_revision
                && binding.status == "active"
                && !binding.device_revoked;
            devices.push(json!({"binding_id":binding.id,"device_name":if verified{proof["device_name"].as_str().unwrap_or(&binding.device_name)}else{&binding.device_name},
                "trusted":trusted,"allowed":allowed,"proof_verified":verified,"safety_code":if verified{proof["safety_code"].as_str().unwrap_or("")}else{pin["safety_code"].as_str().unwrap_or("")},
                "generation":local["generation"].as_u64().unwrap_or(0),"remote_revision":binding.access_revision,"remote_status":binding.status,
                "sync_state":local["sync_state"].as_str().unwrap_or("confirmed"),"online":binding.mobile_online,"device_revoked":binding.device_revoked,
                "replaces_binding_id":binding.replaces_binding_id,"scan_verified":verified && proof["scan_verified"]==true}));
        }
        Ok(
            json!({"profile_id":id,"connection_generation":generation,"origin":profile.config.origin,"account_id":profile.config.account_id,
            "gateway_id":profile.config.gateway_id,"devices":devices}),
        )
    }
    pub fn begin_mobile_access(
        &self,
        id: &str,
        generation: u64,
        binding: &MobileBinding,
        allowed: bool,
        expected: u64,
        confirm: bool,
    ) -> Result<(String, u64)> {
        let profile = self.checked_binding(id, generation, binding)?;
        ensure!(binding.access_revision == expected, "设备授权修订已变化");
        let target = binding.id.to_string();
        let key = scope(id, &profile);
        let mut pins = read(&self.root, "cloud-bindings.json")?;
        if allowed {
            if confirm {
                ensure!(binding.status == "pending", "设备已不在配对状态");
                let proofs = read(&self.root, "cloud-device-proofs.json")?;
                let proof = &proofs[&key][&target];
                ensure!(
                    proof["installation_id"] == binding.installation_id.to_string()
                        && proof["mobile_public_key"] == binding.mobile_public_key
                        && proof["expires_at"]
                            .as_f64()
                            .is_some_and(|deadline| deadline > now() as f64),
                    "配对证明缺失或已过期"
                );
                if pins.get(id).is_none() {
                    pins[id] = json!({});
                }
                let mut pin = json!({"gateway_id":profile.config.gateway_id});
                for field in [
                    "mobile_public_key",
                    "preview_public_key",
                    "device_name",
                    "safety_code",
                ] {
                    pin[field] = proof[field].clone();
                }
                if pins[id][&target].is_object() {
                    for field in ["gateway_id", "mobile_public_key", "preview_public_key"] {
                        ensure!(pins[id][&target][field] == pin[field], "设备信任身份已变化");
                    }
                }
                pins[id][&target] = pin;
                self.write_mobile("cloud-bindings.json", &pins)?;
            } else {
                ensure!(
                    pins[id][&target]["gateway_id"] == profile.config.gateway_id
                        && pins[id][&target]["mobile_public_key"] == binding.mobile_public_key,
                    "请先在本机批准配对"
                );
            }
        }
        let mut records = read(&self.root, "cloud-access.json")?;
        if records.get(&key).is_none() {
            records[&key] = json!({});
        }
        let next = records[&key][&target]["generation"]
            .as_u64()
            .unwrap_or(0)
            .checked_add(1)
            .context("设备授权代次耗尽")?;
        ensure!(next < (1_u64 << 53), "设备授权代次耗尽");
        records[&key][&target] = json!({"allowed":false,"generation":next,"requested_allowed":allowed,"expected_revision":expected,
            "remote_revision":expected,"remote_status":binding.status,"sync_state":"unconfirmed"});
        self.write_mobile("cloud-access.json", &records)?;
        Ok((binding.mobile_public_key.clone(), next))
    }
    pub fn finish_mobile_access(
        &self,
        id: &str,
        generation: u64,
        binding: &MobileBinding,
        operation: u64,
        allowed: bool,
        expected: u64,
    ) -> Result<()> {
        let profile = self.checked_binding(id, generation, binding)?;
        let key = scope(id, &profile);
        let target = binding.id.to_string();
        ensure!(
            binding.status == if allowed { "active" } else { "disabled" }
                && binding.access_revision == expected + 1,
            "云设备授权回执不匹配"
        );
        let mut records = read(&self.root, "cloud-access.json")?;
        let record = &mut records[&key][&target];
        ensure!(
            record["generation"] == operation
                && record["requested_allowed"] == allowed
                && record["expected_revision"] == expected,
            "设备授权结果已过期"
        );
        record["allowed"] = json!(allowed);
        record["sync_state"] = json!("confirmed");
        record["remote_revision"] = json!(binding.access_revision);
        record["remote_status"] = json!(&binding.status);
        self.write_mobile("cloud-access.json", &records)
    }
}
pub fn mobile_permission(
    root: &Path,
    id: &str,
    generation: u64,
    binding: &MobileBinding,
) -> Result<Value> {
    let identity = directory_identity(root)?.context("云账号目录已变化")?;
    let accounts = AccountStore::open(root)?;
    let view = accounts.mobile_directory(id, generation, std::slice::from_ref(binding))?;
    ensure!(
        view["devices"][0]["allowed"] == true,
        "手机访问未获本机授权"
    );
    let pins = read(root, "cloud-bindings.json")?;
    let pin = pins[id][binding.id.to_string()].clone();
    verify_directory(root, identity)?;
    Ok(pin)
}
