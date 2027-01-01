use super::{Scope, response_json};
use anyhow::{Context, Result, bail, ensure};
use axum::extract::ws::{Message, WebSocket};
use base64::{Engine, engine::general_purpose::STANDARD};
use bridge_cloud_protocol::{
    ControlCipher, Frame, control_prologue, handshake, handshake_read, handshake_write, key,
    pairing_safety_code, public_key,
};
use bridge_storage::cloud::{AccountStore, GatewayCredential, MobileBinding, mobile_permission};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{task::spawn_blocking, time::timeout};
use uuid::Uuid;
use zeroize::Zeroizing;

pub(super) struct Authority {
    root: PathBuf,
    id: String,
    generation: u64,
    private: Zeroizing<[u8; 32]>,
    preview: Zeroizing<[u8; 32]>,
    pub(super) events: Arc<Events>,
}
pub(super) struct Events {
    pub pairings: Mutex<std::collections::BTreeMap<Uuid, Value>>,
    pub changed: tokio::sync::watch::Sender<Value>,
}
impl Default for Events {
    fn default() -> Self {
        Self {
            pairings: Mutex::default(),
            changed: tokio::sync::watch::channel(Value::Null).0,
        }
    }
}
impl Authority {
    pub fn new(
        root: PathBuf,
        id: String,
        generation: u64,
        credential: &GatewayCredential,
        events: Arc<Events>,
    ) -> Result<Self> {
        Ok(Self {
            root,
            id,
            generation,
            private: Zeroizing::new(key(&credential.control_private)?),
            preview: Zeroizing::new(key(&credential.preview_private)?),
            events,
        })
    }
    pub fn check_grant(&self, authority: &super::Authority, id: Uuid, value: &Value) -> Result<()> {
        let settings = &value["settings"];
        ensure!(
            value["protocol"] == "vnt-v1"
                && value["origin"] == authority.origin
                && value["account_id"] == authority.device.account_id.to_string()
                && value["device_id"] == authority.device.id.to_string()
                && settings["scope_id"] == id.to_string()
                && settings["role"] == "gateway"
                && settings["credential"] == authority.device.device_token
                && settings["service"] == "bridge.mobile.v1"
                && settings["server"]
                    == format!(
                        "{}/v1/transport/connect",
                        authority.origin.replacen("https:", "wss:", 1)
                    )
                && settings["generation"]
                    .as_u64()
                    .is_some_and(|generation| generation > 0),
            "手机传输授权身份不匹配"
        );
        let binding: MobileBinding = serde_json::from_value(value["binding"].clone())?;
        binding.validate(authority.device.id)?;
        ensure!(
            binding.id == id
                && !binding.device_revoked
                && matches!(binding.status.as_str(), "pending" | "active"),
            "手机绑定已撤销或关闭"
        );
        ensure!(
            key(&binding.gateway_public_key)? == public_key(self.private.as_ref())?,
            "网关私钥与手机绑定不匹配"
        );
        Ok(())
    }
    async fn binding(&self, authority: &super::Authority, id: Uuid) -> Result<MobileBinding> {
        let value = response_json(
            authority
                .client
                .get(format!("{}/v1/gateway/bindings/{id}", authority.origin))
                .bearer_auth(&authority.device.device_token),
        )
        .await?;
        let binding: MobileBinding = serde_json::from_value(value)?;
        binding.validate(authority.device.id)?;
        ensure!(
            binding.id == id && !binding.device_revoked,
            "手机绑定身份已变化"
        );
        Ok(binding)
    }
    async fn permission(&self, binding: MobileBinding) -> Result<Value> {
        let root = self.root.clone();
        let id = self.id.clone();
        let generation = self.generation;
        spawn_blocking(move || mobile_permission(&root, &id, generation, &binding)).await?
    }
}
fn wire_error(error: impl std::fmt::Display) -> axum::Error {
    axum::Error::new(std::io::Error::other(error.to_string()))
}
async fn write(
    socket: &mut WebSocket,
    binding: Uuid,
    channel: Uuid,
    payload: Vec<u8>,
    kind: u8,
) -> Result<()> {
    let frame = Frame {
        binding,
        channel,
        payload,
        kind,
    };
    timeout(
        Duration::from_secs(10),
        socket.send(Message::Binary(frame.encode()?.into())),
    )
    .await??;
    Ok(())
}
async fn read(socket: &mut WebSocket, binding: Uuid, channel: Uuid) -> Result<Vec<u8>> {
    let Some(Ok(Message::Binary(bytes))) = timeout(Duration::from_secs(15), socket.next()).await?
    else {
        bail!("手机通道已关闭")
    };
    let frame = Frame::decode(&bytes)?;
    ensure!(
        frame.kind == 2 && frame.binding == binding && frame.channel == channel,
        "手机通道代次不匹配"
    );
    Ok(frame.payload)
}
async fn send_control(
    socket: &mut WebSocket,
    cipher: &mut ControlCipher,
    binding: Uuid,
    channel: Uuid,
    value: Value,
) -> Result<()> {
    let mut bytes = vec![0];
    bytes.extend(serde_json::to_vec(&value)?);
    write(socket, binding, channel, cipher.encrypt(&bytes)?, 2).await
}
async fn read_control(
    socket: &mut WebSocket,
    cipher: &mut ControlCipher,
    binding: Uuid,
    channel: Uuid,
) -> Result<Value> {
    let bytes = cipher.decrypt(&read(socket, binding, channel).await?)?;
    ensure!(bytes.first() == Some(&0), "手机控制帧无效");
    Ok(serde_json::from_slice(&bytes[1..])?)
}
pub(super) async fn serve(socket: WebSocket, scope: &Scope) -> Result<()> {
    let authority = scope.authority.mobile.as_ref().context("手机接入未启用")?;
    let binding = authority.binding(&scope.authority, scope.id).await?;
    serve_admitted(socket, scope, binding).await
}
#[cfg(test)]
mod tests;
async fn serve_admitted(
    mut socket: WebSocket,
    scope: &Scope,
    binding: MobileBinding,
) -> Result<()> {
    let authority = scope.authority.mobile.as_ref().context("手机接入未启用")?;
    let mobile = key(&binding.mobile_public_key)?;
    let desktop = public_key(authority.private.as_ref())?;
    let channel = Uuid::new_v4();
    write(&mut socket, scope.id, channel, desktop.to_vec(), 1).await?;
    let prologue = control_prologue(
        &scope.authority.origin,
        scope.authority.device.id,
        scope.id,
        channel,
        &desktop,
        &mobile,
    )?;
    let mut handshake = handshake(authority.private.as_ref(), &mobile, &prologue, false)?;
    handshake_read(&mut handshake, &read(&mut socket, scope.id, channel).await?)?;
    write(
        &mut socket,
        scope.id,
        channel,
        handshake_write(&mut handshake)?,
        2,
    )
    .await?;
    let mut cipher = ControlCipher::new(handshake)?;
    send_control(
        &mut socket,
        &mut cipher,
        scope.id,
        channel,
        json!({"kind":"ready"}),
    )
    .await?;
    ensure!(
        read_control(&mut socket, &mut cipher, scope.id, channel).await?
            == json!({"kind":"key_confirm"}),
        "手机密钥确认无效"
    );
    send_control(
        &mut socket,
        &mut cipher,
        scope.id,
        channel,
        json!({"kind":"key_confirmed"}),
    )
    .await?;
    let request = read_control(&mut socket, &mut cipher, scope.id, channel).await?;
    let preview = request["preview_public_key"]
        .as_str()
        .context("缺少手机预览公钥")?;
    let preview_key = key(preview)?;
    let desktop_preview = public_key(authority.preview.as_ref())?;
    let safety = pairing_safety_code(
        &scope.authority.origin,
        scope.authority.device.id,
        scope.id,
        authority.private.as_ref(),
        &mobile,
        &desktop,
        &mobile,
        &desktop_preview,
        &preview_key,
    )?;
    if request["kind"] == "pair" {
        ensure!(
            request
                .as_object()
                .is_some_and(|fields| fields.keys().all(|name| [
                    "kind",
                    "device_name",
                    "preview_public_key",
                    "scan_token"
                ]
                .contains(&name.as_str()))),
            "配对请求含未知字段"
        );
        let root = authority.root.clone();
        let id = authority.id.clone();
        let generation = authority.generation;
        let selected = binding.clone();
        let preview = preview.to_owned();
        let name = request["device_name"]
            .as_str()
            .context("缺少手机名称")?
            .to_owned();
        let saved_safety = safety.clone();
        let (proof, fresh) = spawn_blocking(move || {
            let store = AccountStore::open(root)?;
            let fresh = store
                .mobile_pairing(&id, generation, selected.id)?
                .is_none();
            let proof =
                store.mobile_proof(&id, generation, &selected, &preview, &name, &saved_safety)?;
            Ok::<_, anyhow::Error>((proof, fresh))
        })
        .await??;
        if fresh {
            let requested_at = SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis() as u64;
            authority.events.pairings.lock().unwrap().insert(scope.id,json!({"binding_id":scope.id,"requested_at_ms":requested_at,"expires_at_ms":proof["expires_at"].as_u64().unwrap_or(0)*1000}));
            authority
                .events
                .changed
                .send_replace(json!({"pairing":true,"directory":true}));
        }
        let scanned = if let Some(token) = request.get("scan_token") {
            let supplied = token.as_str().context("配对扫码信息无效")?;
            ensure!(
                supplied.len() == 32
                    && bool::from(subtle::ConstantTimeEq::ct_eq(
                        supplied.as_bytes(),
                        proof["scan_token"].as_str().unwrap_or("").as_bytes()
                    )),
                "配对二维码已变化"
            );
            true
        } else {
            false
        };
        // Scan confirmation is persisted before dispatch; a lost cloud receipt is
        // resolved by an explicit desktop operation, never another scan.
        if scanned {
            confirm_scan(authority, &scope.authority, &binding).await?;
            authority.events.pairings.lock().unwrap().remove(&scope.id);
            authority
                .events
                .changed
                .send_replace(json!({"directory":true}));
        }
        send_control(&mut socket,&mut cipher,scope.id,channel,json!({"kind":"pair_pending","desktop_preview_public_key":STANDARD.encode(desktop_preview),"safety_code":safety,"scan_verified":scanned})).await?;
        return Ok(());
    }
    ensure!(
        request == json!({"kind":"authorize","preview_public_key":preview}),
        "手机授权请求无效"
    );
    let pin = authority.permission(binding.clone()).await?;
    ensure!(
        pin["preview_public_key"] == preview && pin["safety_code"] == safety,
        "手机配对身份已变化"
    );
    send_control(
        &mut socket,
        &mut cipher,
        scope.id,
        channel,
        json!({"kind":"authorized","desktop_preview_public_key":STANDARD.encode(desktop_preview)}),
    )
    .await?;
    let cipher = Arc::new(Mutex::new(cipher));
    let (sink, input) = socket.split();
    let outbound_cipher = cipher.clone();
    let outgoing = Box::pin(sink.with(move |message: Message| {
        let result = (|| -> Result<Message> {
            let bytes = match message {
                Message::Text(text) => [&[0][..], text.as_bytes()].concat(),
                Message::Binary(bytes) => bytes.to_vec(),
                _ => bail!("手机输出帧无效"),
            };
            let payload = outbound_cipher.lock().unwrap().encrypt(&bytes)?;
            Ok(Message::Binary(
                Frame {
                    kind: 2,
                    binding: scope.id,
                    channel,
                    payload,
                }
                .encode()?
                .into(),
            ))
        })()
        .map_err(wire_error);
        std::future::ready(result)
    }));
    let expires = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs() + 12 * 3600;
    let incoming = input.map(move |message| {
        (|| -> Result<Message> {
            let Message::Binary(bytes) = message? else {
                bail!("手机输入帧无效")
            };
            let frame = Frame::decode(&bytes)?;
            ensure!(
                frame.kind == 2 && frame.binding == scope.id && frame.channel == channel,
                "手机通道代次已变化"
            );
            let bytes = cipher.lock().unwrap().decrypt(&frame.payload)?;
            match bytes.first() {
                Some(0) => {
                    let mut value: Value = serde_json::from_slice(&bytes[1..])?;
                    if value["kind"] == "request" {
                        value["account_id"] = json!(scope.authority.device.account_id);
                        value["session_id"] = json!(scope.session);
                        value["base"] = json!(format!("/d/{}", scope.authority.device.id));
                        value["origin"] = json!(scope.authority.web_origin);
                        value["csrf"] = json!("s".repeat(43));
                        value["expires"] = json!(expires);
                    }
                    Ok(Message::Text(value.to_string().into()))
                }
                Some(1) => Ok(Message::Binary(bytes.into())),
                _ => bail!("手机记录类型无效"),
            }
        })()
        .map_err(wire_error)
    });
    let watch = async {
        loop {
            tokio::time::sleep(Duration::from_secs(1)).await;
            if authority.permission(binding.clone()).await.is_err() {
                break;
            }
        }
    };
    tokio::select! {_ = watch=>Ok(()), result=super::forward::serve_parts(outgoing,incoming,scope)=>result}
}
async fn confirm_scan(
    authority: &Authority,
    parent: &super::Authority,
    binding: &MobileBinding,
) -> Result<()> {
    let root = authority.root.clone();
    let id = authority.id.clone();
    let generation = authority.generation;
    let selected = binding.clone();
    let begin = spawn_blocking(move || {
        AccountStore::open(root)?.begin_mobile_scan(&id, generation, &selected)
    })
    .await??;
    let Some((mobile, operation)) = begin else {
        return Ok(());
    };
    let body = json!({"allowed":true,"expected_revision":binding.access_revision,"mobile_public_key":mobile,"confirm_pairing":true,"replace_binding_id":binding.replaces_binding_id});
    let value = response_json(
        parent
            .client
            .post(format!(
                "{}/v1/gateway/bindings/{}/access",
                parent.origin, binding.id
            ))
            .bearer_auth(&parent.device.device_token)
            .json(&body),
    )
    .await?;
    let result: MobileBinding = serde_json::from_value(value)?;
    ensure!(
        result.id == binding.id && result.mobile_public_key == binding.mobile_public_key,
        "配对授权回执身份不匹配"
    );
    let root = authority.root.clone();
    let id = authority.id.clone();
    let expected = binding.access_revision;
    spawn_blocking(move || {
        AccountStore::open(root)?
            .finish_mobile_access(&id, generation, &result, operation, true, expected)
    })
    .await?
}
