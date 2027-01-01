//! A single blocking worker serializes the signed file slot, including shutdown.
//! It never shares a token or a generation with a previous application instance.
mod staged;

use super::super::client_accounts::native::{identity, pin_directory};
use anyhow::{Context, Result, bail, ensure};
use aws_lc_rs::hmac;
use bridge_platform::{
    LocalDirectoryIdentity,
    verified_path::{directory_identity, read_verified_file},
};
use bridge_providers::claude_desktop::{Change, Connector, REVISION};
use bridge_storage::{replace, secret};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    fs::File,
    path::{Path, PathBuf},
    sync::{Arc, atomic::Ordering},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use uuid::Uuid;
use zeroize::Zeroizing;

const MAX_PACKET: u64 = 32 * 1024 * 1024;
const CLOSED: &str = "Claude Desktop 连接已失效，请重新初始化";
const INVALID: &str = "Claude Desktop 签名回执无效";
const POLL: Duration = Duration::from_millis(150);

fn now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    payload: String,
    signature: String,
}

pub(super) struct Mailbox {
    pub(super) account_kind: Option<&'static str>,
    workspace: PathBuf,
    directory: LocalDirectoryIdentity,
    _pin: File,
    generation: String,
    key: hmac::Key,
    staged: Option<staged::Receiver>,
    last_direct: Option<crate::verified_path::FileIdentity>,
    capabilities: Value,
    seq: u64,
    last_heartbeat: f64,
    closed: bool,
    flags: Arc<super::Flags>,
}

impl Mailbox {
    pub fn prepare(
        workspace: PathBuf,
        profile: &Path,
        flags: Arc<super::Flags>,
    ) -> Result<(Self, Zeroizing<String>)> {
        let directory = directory_identity(&workspace)?;
        let pin = pin_directory(&directory)?;
        let token = Zeroizing::new(secret());
        let generation = Uuid::new_v4().simple().to_string();
        let key = hmac::Key::new(hmac::HMAC_SHA256, token.as_bytes());
        let staged = staged::Receiver::new(profile, &token)?;
        let script = super::bootstrap::script(&workspace, &token, &generation)?;
        let mailbox = Self {
            account_kind: None,
            workspace,
            directory,
            _pin: pin,
            generation,
            key,
            staged: Some(staged),
            last_direct: None,
            capabilities: Value::Null,
            seq: 0,
            last_heartbeat: 0.,
            closed: false,
            flags,
        };
        mailbox.publish(json!({"type":"idle","seq":0}))?;
        Ok((mailbox, script))
    }

    fn packet(&self, mut value: Value) -> Result<Vec<u8>> {
        value["generation"] = json!(self.generation);
        value["connectorRevision"] = json!(REVISION);
        let payload = serde_json::to_string(&value)?;
        let signature = hex::encode(hmac::sign(&self.key, payload.as_bytes()).as_ref());
        Ok(serde_json::to_vec(
            &json!({"payload":payload,"signature":signature}),
        )?)
    }

    fn verify(&self, bytes: &[u8]) -> Result<Value> {
        let envelope: Envelope = serde_json::from_slice(bytes).context(INVALID)?;
        ensure!(
            envelope.signature.len() == 64
                && !envelope.signature.bytes().any(|c| c.is_ascii_uppercase()),
            INVALID
        );
        let signature = hex::decode(envelope.signature).context(INVALID)?;
        hmac::verify(&self.key, envelope.payload.as_bytes(), &signature)
            .map_err(|_| anyhow::anyhow!(INVALID))?;
        let value: Value = serde_json::from_str(&envelope.payload).context(INVALID)?;
        ensure!(
            value["generation"] == self.generation
                && value["connectorRevision"].as_u64() == Some(REVISION),
            INVALID
        );
        Ok(value)
    }

    fn write(&self, name: &str, value: Value) -> Result<()> {
        let packet = self.packet(value)?;
        ensure!(packet.len() <= 10 * 1024 * 1024, "Claude 请求过大");
        ensure!(
            directory_identity(&self.workspace)? == self.directory,
            CLOSED
        );
        let path = self.workspace.join(name);
        identity(&path)?;
        replace(&path, &packet)?;
        Ok(())
    }

    fn publish(&self, value: Value) -> Result<()> {
        ensure!(!self.closed, CLOSED);
        self.write("request.json", value)
    }

    fn current(&self) -> Result<bool> {
        ensure!(
            !self.closed && !self.flags.cancelled.load(Ordering::Acquire),
            CLOSED
        );
        let bytes = read_verified_file(
            &self.workspace.join("request.json"),
            Some(&self.directory),
            10 * 1024 * 1024,
            "Claude 请求",
        )?
        .context(CLOSED)?;
        let request = self.verify(&bytes)?;
        ensure!(
            request["seq"] == self.seq
                && matches!(request["type"].as_str(), Some("idle" | "request")),
            CLOSED
        );
        Ok(request["type"] == "idle")
    }

    fn response(&mut self, idle: bool) -> Result<Option<Value>> {
        // A direct response may be incomplete while the native app writes it.
        // A staged response may finish after the next read has already begun.
        let staged = self
            .staged
            .as_mut()
            .map(staged::Receiver::next)
            .transpose()?
            .flatten();
        let response = if let Some((file, bytes)) = staged {
            let reply = self.verify(&bytes)?;
            let receipt = reply["receipt"].as_str().context(INVALID)?;
            ensure!(
                receipt.len() == 32
                    && receipt
                        .bytes()
                        .all(|ch| ch.is_ascii_hexdigit() && !ch.is_ascii_uppercase()),
                INVALID
            );
            self.write("staged-ack.json", json!({"receipt":receipt}))?;
            staged::remove(file)?;
            reply
        } else {
            let path = self.workspace.join("response.json");
            if self.staged.as_ref().is_some_and(staged::Receiver::active) {
                return Ok(None);
            }
            let stamp = identity(&path)?;
            if stamp.is_none() || (self.last_direct == stamp && idle) {
                return Ok(None);
            }
            let Ok(Some(bytes)) =
                read_verified_file(&path, Some(&self.directory), MAX_PACKET, "Claude 回执")
            else {
                return Ok(None);
            };
            let Ok(reply) = self.verify(&bytes) else {
                return Ok(None);
            };
            ensure!(reply.get("receipt").is_none(), INVALID);
            self.staged = None;
            self.last_direct = stamp;
            reply
        };
        let timestamp = response["timestamp"].as_f64().context(INVALID)?;
        let seq = response["seq"].as_u64().context(INVALID)?;
        ensure!(
            seq <= self.seq && (0.0..20.).contains(&(now() - timestamp)),
            CLOSED
        );
        if seq != self.seq || timestamp < self.last_heartbeat {
            return Ok(None);
        }
        if let Some(offer) = response.get("handoffId") {
            ensure!(idle && self.current()?, CLOSED);
            let id = offer.as_str().context(INVALID)?;
            ensure!(
                id.strip_prefix(&format!("{}:{}:", self.generation, self.seq))
                    .is_some_and(|suffix| suffix.parse::<u64>().is_ok())
                    && id.len() < 128
                    && response["connected"] == false
                    && (self.seq == 0 || response["done"] == true),
                INVALID
            );
            // No further write, even if acknowledgement fails partway through.
            self.closed = true;
            self.write(
                "request.json",
                json!({"type":"handoff-ack","seq":self.seq,"handoffId":id}),
            )?;
            bail!(CLOSED);
        }
        ensure!(
            response["connected"] == true && response["done"].is_boolean(),
            CLOSED
        );
        let surfaces = &response["surfaces"];
        ensure!(
            surfaces["code"]
                .as_array()
                .is_some_and(|methods| methods.iter().any(|v| v == "mobileList")
                    && methods.iter().any(|v| v == "getAll")),
            INVALID
        );
        if self.capabilities.is_null() {
            self.capabilities = surfaces.clone();
        }
        ensure!(&self.capabilities == surfaces, CLOSED);
        self.last_heartbeat = timestamp;
        Ok(Some(response))
    }

    pub fn handshake(&mut self) -> Result<()> {
        let deadline = Instant::now() + Duration::from_secs(9);
        while Instant::now() < deadline {
            ensure!(self.current()?, CLOSED);
            if let Some(reply) = self.response(true)? {
                ensure!(
                    reply["done"] == false && reply.get("error").is_none(),
                    INVALID
                );
                return Ok(());
            }
            std::thread::sleep(POLL);
        }
        bail!("Claude 连接未确认，请在 Code 中核对连接目录的信任状态")
    }

    pub fn poll(&mut self) -> Result<()> {
        ensure!(self.current()?, CLOSED);
        self.response(true)?;
        ensure!((0.0..20.).contains(&(now() - self.last_heartbeat)), CLOSED);
        Ok(())
    }

    pub fn stop(&mut self) -> Result<()> {
        if self.closed {
            return Ok(());
        }
        let packet = read_verified_file(
            &self.workspace.join("request.json"),
            Some(&self.directory),
            10 * 1024 * 1024,
            "Claude 请求",
        )?
        .context(CLOSED)?;
        let current = self.verify(&packet)?;
        ensure!(
            current["seq"] == self.seq
                && matches!(current["type"].as_str(), Some("idle" | "request")),
            CLOSED
        );
        self.publish(json!({"type":"stop","seq":self.seq+1}))?;
        self.closed = true;
        Ok(())
    }
}

impl Connector for Mailbox {
    fn account_kind(&self) -> Option<&str> {
        self.account_kind
    }

    fn supports(&self, surface: &str, name: &str) -> bool {
        self.capabilities[surface]
            .as_array()
            .is_some_and(|methods| methods.iter().any(|m| m == name))
    }

    fn call(&mut self, surface: &str, method: &str, args: Value) -> Result<Value> {
        ensure!(
            matches!(surface, "code" | "cowork")
                && matches!(
                    method,
                    "mobileList"
                        | "mobileDetail"
                        | "mobileHistoryPart"
                        | "mobileAccount"
                        | "mobileArchiveState"
                        | "getSession"
                        | "getSupportedCommands"
                )
                && self.supports(surface, method),
            "Claude 当前连接未提供此读取能力"
        );
        let value = self.exchange(surface, method, args)?;
        ensure!(
            if method == "getSupportedCommands" {
                value.is_array()
            } else {
                value.is_object()
            },
            INVALID
        );
        Ok(value)
    }
}

impl Mailbox {
    pub(super) fn submit(&mut self, change: Change) -> Result<Value> {
        let (surface, method, args) = change.into_parts();
        ensure!(self.supports(surface, method), CLOSED);
        self.exchange(surface, method, args)
    }

    fn exchange(&mut self, surface: &str, method: &str, args: Value) -> Result<Value> {
        self.poll()?;
        let timeout = if method == "sendMessage" { 90 } else { 30 };
        let deadline = Instant::now() + Duration::from_secs(timeout);
        let seq = self.seq + 1;
        self.publish(json!({"type":"request","seq":seq,"surface":surface,"method":method,"args":args,"expires":now()+timeout as f64}))?;
        self.seq = seq;
        while Instant::now() < deadline {
            ensure!(!self.current()?, CLOSED);
            if let Some(mut reply) = self.response(false)?
                && reply["done"] == true
            {
                self.publish(json!({"type":"idle","seq":seq}))?;
                if method == "mobileDetail" && reply["historyPageTooLarge"] == true {
                    return Ok(json!({"historyPageTooLarge":true}));
                }
                ensure!(
                    reply.get("error").is_none() && reply.get("result").is_some(),
                    "Claude Desktop 未确认操作结果"
                );
                return Ok(reply["result"].take());
            }
            std::thread::sleep(POLL);
        }
        bail!("Claude Desktop 回执超时，请检查原应用")
    }
}

impl Drop for Mailbox {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn current_signed_idle_handoff_fences_stop_and_rejects_stale_replies() -> Result<()> {
        let root = tempfile::tempdir()?;
        let (mut slot, _) = Mailbox::prepare(root.path().into(), root.path(), Arc::default())?;
        let response = slot.workspace.join("response.json");
        let reply = json!({"seq":0,"timestamp":now(),"connected":true,"done":false,
            "surfaces":{"code":["getAll","mobileList"]}});
        let valid = slot.packet(reply.clone())?;
        let mut envelope: Value = serde_json::from_slice(&valid)?;
        envelope["signature"] = json!("0".repeat(64));
        ensure!(slot.verify(&serde_json::to_vec(&envelope)?).is_err());
        for override_field in [
            json!({"connectorRevision":REVISION - 1}),
            json!({"connectorRevision":REVISION as f64}),
            json!({"generation":"previous"}),
        ] {
            let mut data = slot.verify(&valid)?;
            data.as_object_mut()
                .unwrap()
                .extend(override_field.as_object().unwrap().clone());
            let payload = serde_json::to_string(&data)?;
            let signature = hex::encode(hmac::sign(&slot.key, payload.as_bytes()).as_ref());
            let wrong = serde_json::to_vec(&json!({"payload":payload,"signature":signature}))?;
            ensure!(slot.verify(&wrong).is_err());
        }
        replace(&response, &valid)?;
        slot.handshake()?;
        let mut stale = reply;
        stale["timestamp"] = json!(now() - 25.);
        replace(&response, &slot.packet(stale)?)?;
        ensure!(slot.poll().is_err());
        let offer = format!("{}:0:123456", slot.generation);
        replace(
            &response,
            &slot.packet(
                json!({"handoffId":offer,"connected":false,"seq":0,"timestamp":now(),"done":false}),
            )?,
        )?;
        ensure!(slot.poll().is_err() && slot.closed);
        ensure!(slot.publish(json!({"type":"idle","seq":0})).is_err());
        slot.stop()?;
        let ack = slot.verify(&std::fs::read(slot.workspace.join("request.json"))?)?;
        ensure!(ack["type"] == "handoff-ack" && ack["handoffId"] == offer);
        Ok(())
    }
}
