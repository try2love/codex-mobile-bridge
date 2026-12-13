//! VNT carries business data; the cloud socket only invalidates authority.
use super::*;

pub(super) fn settings(value: &Value, secret: &BindingSecrets) -> Result<bridge_vnt::Settings> {
    if value["protocol"] != "vnt-v1"
        || value["origin"] != secret.connection.origin
        || value["account_id"] != secret.connection.account_id
        || value["device_id"] != secret.installation_id
        || value["binding"]["id"] != secret.connection.binding_id {
        return Err(invalid());
    }
    let settings: bridge_vnt::Settings = serde_json::from_value(value["settings"].clone())?;
    if settings.role != "mobile" || settings.scope_id != secret.connection.binding_id
        || settings.service != bridge_vnt::MOBILE_SERVICE || settings.credential != secret.device_token
        || settings.server != format!("wss://{}/v1/transport/connect",
            secret.connection.origin.split_once("://").ok_or_else(invalid)?.1) {
        return Err(invalid());
    }
    checked(settings.validate())?;
    Ok(settings)
}

pub(super) async fn open(
    settings: bridge_vnt::Settings,
    probe: Option<bridge_vnt::ProbeRole>,
) -> Result<(Box<dyn BusinessWire>, Option<bridge_vnt::Runtime>)> {
    checked(settings.validate())?;
    #[cfg(test)]
    if let Some(stream) = crate::relay_coexistence_tests::business_stream(&settings).await {
        return Ok((Box::new(stream?), None));
    }
    let startup = crate::diagnostics::Span::new("vnt.local");
    let runtime = match probe {
        Some(role) => bridge_vnt::Runtime::start_with_probe(settings, role).await,
        None => bridge_vnt::Runtime::start(settings).await,
    }.map_err(|_| { startup.mark("failed"); BridgeError::Network })?;
    startup.mark("success");
    drop(startup);
    let stream_timing = crate::diagnostics::Span::new("vnt.stream");
    let stream = runtime.open().await.map_err(|_| { stream_timing.mark("failed"); BridgeError::Network })?;
    stream_timing.mark("success");
    Ok((Box::new(stream), Some(runtime)))
}

fn denied(result: Result<Value>, secret: &BindingSecrets) -> bool {
    match result {
        Ok(value) => value["access"]["version"] == 1
            && value["access"]["origin"] == secret.connection.origin
            && value["access"]["account_id"] == secret.connection.account_id
            && value["access"]["device_id"] == secret.installation_id
            && value["bindings"].as_array().is_some_and(|rows| !rows.iter().any(|row|
                row["id"] == secret.connection.binding_id && row["access_allowed"] == true)),
        Err(BridgeError::Http { status: 401..=403, .. }) => true,
        Err(BridgeError::Relay(code)) => matches!(code.as_str(), "access_denied" | "login_required" | "entitlement_required" | "authentication_required"),
        _ => false,
    }
}

pub(super) fn watch(authority: Arc<RwLock<BindingSecrets>>, closed: CancellationToken,
                   status: tokio::sync::watch::Sender<String>) {
    tokio::spawn(async move {
        let secret = authority.read().unwrap().clone();
        loop {
            if closed.is_cancelled() { return; }
            let task = async {
                let mut request = websocket_url(&secret.connection.origin)?.into_client_request().map_err(|_| invalid())?;
                request.headers_mut().insert("Authorization", format!("Bearer {}", secret.device_token).parse().map_err(|_| invalid())?);
                request.headers_mut().insert("X-Bridge-Binding", secret.connection.binding_id.parse().map_err(|_| invalid())?);
                request.headers_mut().insert("Sec-WebSocket-Protocol", "bridge-control-v1".parse().unwrap());
                let (mut socket, response) = tls::connect(request, WebSocketConfig::default().max_message_size(Some(4096))).await?;
                if response.headers().get("Sec-WebSocket-Protocol").and_then(|v| v.to_str().ok()) != Some("bridge-control-v1") { return Err(invalid()); }
                // Revalidate after reconnect as well as after an authenticated change notice.
                let mut check = true;
                loop {
                    if check {
                        let result = api(&secret.connection.origin, "/v1/mobile/bindings", Method::GET, None, &secret.device_token).await;
                        if denied(result, &secret) { return Ok(true); }
                    }
                    check = false;
                    match socket.next().await {
                        Some(Ok(Message::Text(raw))) => {
                            let value: Value = serde_json::from_str(&raw)?;
                            check = value["kind"] == "access_changed" && value["origin"] == secret.connection.origin
                                && value["account_id"] == secret.connection.account_id && value["device_id"] == secret.installation_id
                                && (value["binding_id"] == "" || value["binding_id"] == secret.connection.binding_id);
                        }
                        Some(Ok(Message::Ping(raw))) => socket.send(Message::Pong(raw)).await.map_err(|_| BridgeError::Network)?,
                        Some(Ok(Message::Pong(_))) => {},
                        _ => return Err(BridgeError::Network),
                    }
                }
            };
            let result = tokio::select! { _ = closed.cancelled() => return, result = task => result };
            let rejected = match result { Ok(value) => value, Err(error) => denied(Err(error), &secret) };
            if rejected && !closed.is_cancelled() && authority.read().unwrap().device_token == secret.device_token {
                status.send_replace("access_denied".into());
                closed.cancel();
                return;
            }
            tokio::select! { _ = closed.cancelled() => return, _ = tokio::time::sleep(Duration::from_secs(3)) => {} }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn secret() -> BindingSecrets {
        BindingSecrets {
            connection: RelayConnection { origin: "https://cloud.example.test".into(), account_id: "account".into(),
                gateway_id: Uuid::new_v4().to_string(), binding_id: Uuid::new_v4().to_string(), desktop_public_key: b64(&[9;32]) },
            installation_id: "device".into(), device_token: "t".repeat(43), control_private: b64(&[7;32]),
            control_public: b64(&[7;32]), preview_private: b64(&[5;32]), preview_public: b64(&[5;32]),
            desktop_preview_public: b64(&[4;32]), device_name: "fixture".into(), pairing_code: String::new(),
        }
    }

    #[test]
    fn transport_response_is_bound_to_identity_service_and_fixed_ingress() {
        let secret = secret();
        let value = json!({"protocol":"vnt-v1", "origin":secret.connection.origin, "account_id":secret.connection.account_id,
            "device_id":secret.installation_id,"binding":{"id":secret.connection.binding_id},"settings":{
                "scope_id":secret.connection.binding_id,"generation":1,"role":"mobile","node":"002","peer":"001",
                "group":"fixture1234567890","secret":"s".repeat(43),"credential":secret.device_token,
                "server":"wss://cloud.example.test/v1/transport/connect","service":bridge_vnt::MOBILE_SERVICE}});
        assert!(settings(&value, &secret).is_ok());
        for (pointer, replacement) in [
            ("/protocol", json!("easytier-v1")), ("/origin", json!("https://other.example.test")),
            ("/account_id", json!("other")), ("/device_id", json!("other")), ("/binding/id", json!("other")),
            ("/settings/scope_id", json!("other")), ("/settings/generation", json!(0)),
            ("/settings/role", json!("gateway")), ("/settings/service", json!("bridge.remote-desktop.v1")),
            ("/settings/credential", json!("x".repeat(43))), ("/settings/peer", json!("002")),
            ("/settings/server", json!("wss://other.example.test/v1/transport/connect")),
            ("/settings/server", json!("wss://cloud.example.test/v1/transport/connect?token=secret")),
            ("/settings/server", json!("wss://cloud.example.test/other")),
        ] {
            let mut changed = value.clone();
            *changed.pointer_mut(pointer).unwrap() = replacement;
            assert!(settings(&changed, &secret).is_err(), "accepted invalid {pointer}");
        }
    }

    #[test]
    fn only_current_authority_denial_terminates_a_live_session() {
        let secret = secret();
        let allowed = json!({"access":{"version":1,"origin":secret.connection.origin,
            "account_id":secret.connection.account_id,"device_id":secret.installation_id},
            "bindings":[{"id":secret.connection.binding_id,"access_allowed":true}]});
        assert!(!denied(Ok(allowed.clone()), &secret));
        let mut revoked = allowed;
        revoked["bindings"][0]["access_allowed"] = json!(false);
        assert!(denied(Ok(revoked.clone()), &secret));
        for field in ["origin", "account_id", "device_id"] {
            let mut foreign = revoked.clone(); foreign["access"][field] = json!("other");
            assert!(!denied(Ok(foreign), &secret));
        }
        assert!(!denied(Err(BridgeError::Network), &secret));
        assert!(!denied(Err(BridgeError::Tls), &secret));
        for (status, expected) in [(401,true), (402,true), (403,true), (503,false)] {
            assert_eq!(denied(Err(BridgeError::Http { status, code: String::new(), message: String::new() }), &secret), expected);
        }
    }
}
