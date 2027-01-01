use super::{Auth, Book, Session, token_key, unix_seconds};
use axum::{
    extract::Request,
    http::{HeaderMap, header},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use bridge_storage::session_transfer::{RouteRenewRequest, constant_time_eq_hex};
use ring::signature::{ECDSA_P256_SHA256_FIXED, UnparsedPublicKey};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    net::IpAddr,
    sync::Mutex,
    time::{Duration, Instant},
};
use subtle::ConstantTimeEq;
use uuid::Uuid;

const WINDOW: u64 = 60;
const CAPACITY: usize = 65536;

#[derive(Clone, Default)]
pub(crate) struct DeviceRequest {
    pub key: Option<String>,
    pub confirmation: Option<String>,
    pub rejected: bool,
}

#[derive(Clone)]
pub(super) struct Pending {
    pub owner: String,
    public: String,
    code: String,
    deadline: Instant,
}

impl Pending {
    pub(super) fn current(&self, sessions: &HashMap<String, Session>) -> bool {
        self.deadline > Instant::now()
            && sessions.get(&self.owner).is_some_and(|session| {
                session.trusted_device
                    && session.device_key.is_none()
                    && session.valid_at(unix_seconds())
            })
    }
}

impl Session {
    pub(super) fn valid_at(&self, now: u64) -> bool {
        self.expires_at == 0 || self.expires_at > now
    }
}

impl Book {
    fn request_confirmation(&mut self, owner: &str, public: &str) -> Option<String> {
        self.pending.retain(|entry| entry.current(&self.sessions));
        if let Some(row) = self
            .pending
            .iter()
            .find(|row| row.owner == owner && row.public == public)
        {
            return Some(row.code.clone());
        }
        if self.pending.iter().filter(|row| row.owner == owner).count() >= 4 {
            return None;
        }
        let code = format!("{:06}", rand::random_range(0..1_000_000u32));
        if self.pending.iter().any(|row| row.code == code) {
            return None;
        }
        self.pending.push(Pending {
            owner: owner.to_owned(),
            public: public.to_owned(),
            code: code.clone(),
            deadline: Instant::now() + Duration::from_secs(300),
        });
        Some(code)
    }

    pub(super) fn approve_device(&mut self, id: &str, code: &str) -> Result<(), String> {
        if code.len() != 6 || !code.bytes().all(|b| b.is_ascii_digit()) {
            return Err("请输入手机上显示的六位确认码".into());
        }
        let pending = self
            .pending
            .iter()
            .find(|row| {
                row.owner == id
                    && row.current(&self.sessions)
                    && bool::from(row.code.as_bytes().ct_eq(code.as_bytes()))
            })
            .ok_or("确认码不匹配或已过期，请核对手机和所选设备")?;
        self.sessions
            .get_mut(id)
            .ok_or("登录设备已失效")?
            .device_key = Some(pending.public.clone());
        self.pending.retain(|row| row.owner != id);
        Ok(())
    }
}

#[derive(Default)]
struct Replay {
    used: HashSet<String>,
    expiry: VecDeque<(u64, String)>,
}

pub(super) struct Proofs {
    start: Instant,
    epoch: u64,
    replay: Mutex<Replay>,
}

impl Default for Proofs {
    fn default() -> Self {
        Self {
            start: Instant::now(),
            epoch: unix_seconds(),
            replay: Mutex::default(),
        }
    }
}

pub(super) fn valid_token(value: &str) -> bool {
    value.len() == 43 && URL_SAFE_NO_PAD.decode(value).is_ok_and(|v| v.len() == 32)
}

// Strip only a verified third protocol before the existing WebSocket code
// validates its protocol name and CSRF. Never pass device proofs to Harness.
fn take_proof(headers: &mut HeaderMap) -> Option<String> {
    let duplicate = headers.get_all("x-cmb-device").iter().count() > 1;
    let direct = headers.remove("x-cmb-device");
    if duplicate {
        return None;
    }
    if headers
        .get(header::UPGRADE)
        .is_some_and(|v| v.as_bytes().eq_ignore_ascii_case(b"websocket"))
    {
        let mut offered = headers.get_all(header::SEC_WEBSOCKET_PROTOCOL).iter();
        if let Some(protocol) = offered.next() {
            if offered.next().is_some() {
                return None;
            }
            let parts: Vec<_> = protocol.to_str().ok()?.split(',').map(str::trim).collect();
            if let [name, csrf, proof] = parts.as_slice() {
                if direct.is_some() {
                    return None;
                }
                let value = proof.strip_prefix("cmbproof.")?.to_owned();
                headers.insert(
                    header::SEC_WEBSOCKET_PROTOCOL,
                    format!("{name}, {csrf}").parse().ok()?,
                );
                return Some(value);
            }
        }
    }
    Some(direct?.to_str().ok()?.to_owned())
}

impl Proofs {
    fn now(&self) -> u64 {
        self.epoch.saturating_add(self.start.elapsed().as_secs())
    }

    fn verify(
        &self,
        raw: &str,
        instance: Uuid,
        origin: &str,
        method: &str,
        path: &str,
    ) -> Option<String> {
        if raw.len() != 211 {
            return None;
        }
        let mut parts = raw.split('.');
        if parts.next()? != "v1" {
            return None;
        }
        let (public, stamp, nonce, signature) =
            (parts.next()?, parts.next()?, parts.next()?, parts.next()?);
        if parts.next().is_some()
            || !stamp.bytes().all(|b| b.is_ascii_digit())
            || stamp.len() != 10
            || public.len() != 87
            || nonce.len() != 22
            || signature.len() != 86
        {
            return None;
        }
        let time = stamp.parse::<u64>().ok()?;
        if self.now().abs_diff(time) > WINDOW {
            return None;
        }
        let point = URL_SAFE_NO_PAD.decode(public).ok()?;
        if point.first() != Some(&4) || URL_SAFE_NO_PAD.decode(nonce).ok()?.len() != 16 {
            return None;
        }
        let signed = format!(
            "cmb-device-v1\n{}\n{origin}\n{method}\n{path}\n{stamp}\n{nonce}",
            instance.simple()
        );
        UnparsedPublicKey::new(&ECDSA_P256_SHA256_FIXED, point)
            .verify(signed.as_bytes(), &URL_SAFE_NO_PAD.decode(signature).ok()?)
            .ok()?;
        let mut seen = self.replay.lock().ok()?;
        let now = self.now();
        while seen
            .expiry
            .front()
            .is_some_and(|(expires, _)| *expires < now)
        {
            let (_, expired) = seen.expiry.pop_front()?;
            seen.used.remove(&expired);
        }
        let id = format!("{public}.{nonce}");
        if now.abs_diff(time) > WINDOW
            || seen.used.len() >= CAPACITY
            || !seen.used.insert(id.clone())
        {
            return None;
        }
        seen.expiry.push_back((now + 2 * WINDOW, id));
        Some(public.to_owned())
    }
}

impl Auth {
    pub(crate) fn with_lan(mut self, lan: Option<crate::lan::PublicIdentity>) -> Self {
        self.lan = lan;
        self
    }

    pub(crate) fn proof_clock(&self) -> u64 {
        self.proofs.now()
    }

    pub(crate) fn bootstrap_verifier(&self, origin: &str, id: &str) -> Option<String> {
        let book = self.book.lock().ok()?;
        let now = unix_seconds();
        let mut grants = book
            .grants
            .values()
            .filter(|v| v.origin == origin && v.expires_at > now)
            .filter_map(|v| v.digest.map(hex::encode));
        grants
            .find(|secret| constant_time_eq_hex(&token_key(secret), id))
            .or_else(|| self.phone_verifier(&book, origin, id))
    }

    pub(crate) fn route_verifier(&self, origin: &str, id: &str) -> Option<String> {
        let book = self.book.lock().ok()?;
        self.phone_verifier(&book, origin, id)
    }

    fn phone_verifier(&self, book: &Book, origin: &str, id: &str) -> Option<String> {
        let now = unix_seconds();
        book.sessions
            .iter()
            .filter(|(_, session)| {
                session.trusted_device
                    && session.valid_at(now)
                    && self.permitted_locked(book, session.ip)
            })
            .flat_map(|(key, session)| {
                std::iter::once(key.as_str()).chain(
                    session
                        .routes
                        .route_digests(origin, session.device_key.is_some())
                        .into_iter()
                        .flatten(),
                )
            })
            .find(|secret| constant_time_eq_hex(&token_key(secret), id))
            .map(str::to_owned)
    }

    fn route_origin<'a>(&'a self, headers: &HeaderMap) -> Option<&'a str> {
        let authority = headers.get(header::HOST)?.to_str().ok()?;
        self.lan
            .as_ref()?
            .endpoints
            .iter()
            .find(|origin| origin.strip_prefix("https://") == Some(authority))
            .map(String::as_str)
    }

    pub(super) fn resolve_token<'a>(
        &self,
        book: &'a Book,
        headers: &HeaderMap,
        token: &str,
    ) -> Option<(&'a str, &'a Session)> {
        let digest = token_key(token);
        if !token.starts_with("cmbroute1_") {
            return book
                .sessions
                .get_key_value(&digest)
                .map(|(key, session)| (key.as_str(), session));
        }
        let origin = self.route_origin(headers)?;
        book.sessions
            .iter()
            .find(|(_, session)| {
                session.trusted_device
                    && session.valid_at(unix_seconds())
                    && session
                        .routes
                        .route_digests(origin, session.device_key.is_some())
                        .into_iter()
                        .flatten()
                        .any(|stored| constant_time_eq_hex(stored, &digest))
            })
            .map(|(key, session)| (key.as_str(), session))
    }

    pub(crate) fn mobile_routes(
        &self,
        headers: &HeaderMap,
        gateway_id: &str,
    ) -> anyhow::Result<Option<Value>> {
        let (Some(lan), Some(token)) = (&self.lan, self.token(headers)) else {
            return Ok(None);
        };
        let mut book = self.book.lock().unwrap();
        let Some((owner, session)) = self.resolve_token(&book, headers, token) else {
            return Ok(None);
        };
        if !session.trusted_device
            || !session.valid_at(unix_seconds())
            || session.device_key.is_none()
            || !self.permitted_locked(&book, session.ip)
        {
            return Ok(None);
        }
        let mut routes = session.routes.clone();
        if !token.starts_with("cmbroute1_") && routes.sync_root_token(token, &lan.endpoints) {
            let mut next = book.clone();
            next.sessions.get_mut(owner).unwrap().routes = routes.clone();
            self.persist(&next)?;
            *book = next;
        }
        Ok(Some(
            json!({"deviceId":gateway_id,"endpoints":lan.endpoints,"lanCertificate":lan.certificate,
            "race":{"select":"firstVerified","parallel":4},
            "renewal":if routes.route_renewal.is_some() { "paired" } else { "anchor" },
            "unbound":routes.unbound_endpoints(&lan.endpoints)}),
        ))
    }

    pub(crate) fn renew_routes(
        &self,
        headers: &HeaderMap,
        gateway_id: &str,
        request: &RouteRenewRequest,
    ) -> anyhow::Result<bool> {
        let (Some(lan), Some(token), Some(origin)) =
            (&self.lan, self.token(headers), self.route_origin(headers))
        else {
            return Ok(false);
        };
        let mut book = self.book.lock().unwrap();
        let Some((owner, session)) = self.resolve_token(&book, headers, token) else {
            return Ok(false);
        };
        if !session.trusted_device
            || !session.valid_at(unix_seconds())
            || session.device_key.is_none()
            || !self.permitted_locked(&book, session.ip)
        {
            return Ok(false);
        }
        let Some(route) = session.routes.resolve_route_cookie(owner, token, origin) else {
            return Ok(false);
        };
        let mut routes = session.routes.clone();
        match routes.renew_from_route_token(&route, gateway_id, &lan.endpoints, request) {
            Ok(false) => Ok(true),
            Ok(true) => {
                let mut next = book.clone();
                next.sessions.get_mut(owner).unwrap().routes = routes;
                self.persist(&next)?;
                *book = next;
                Ok(true)
            }
            Err(_) => Ok(false),
        }
    }

    // One signature is consumed at HTTP ingress. Only admitted cookies reach
    // handlers, whose later session checks still observe logout and revocation.
    pub(crate) fn inspect_device(
        &self,
        request: &mut Request,
        instance: Uuid,
        origin: &str,
        peer: IpAddr,
        local: bool,
    ) -> DeviceRequest {
        let mut result = DeviceRequest::default();
        if !local && let Some(raw) = take_proof(request.headers_mut()) {
            let path = request.uri().path_and_query().map_or("/", |v| v.as_str());
            result.key =
                self.proofs
                    .verify(&raw, instance, origin, request.method().as_str(), path);
        }
        let Some(token) = self.token(request.headers()) else {
            return result;
        };
        let mut book = self.book.lock().unwrap();
        let Some((owner, session)) =
            self.resolve_token(&book, request.headers(), token)
                .filter(|(_, v)| {
                    v.valid_at(unix_seconds())
                        && self.permitted_locked(&book, v.ip)
                        && self.permitted_locked(&book, peer)
                })
        else {
            result.rejected = true;
            request.headers_mut().remove(header::COOKIE);
            return result;
        };
        let web = request
            .extensions()
            .get::<crate::cloud::WebRequest>()
            .is_some();
        let authorized = match &session.device_key {
            Some(expected) => !local && result.key.as_ref() == Some(expected),
            None => {
                local
                    && peer.is_loopback()
                    && session.ip.is_loopback()
                    && session.source
                        == if web {
                            "cloud-web"
                        } else if request
                            .extensions()
                            .get::<crate::cloud::MobileRequest>()
                            .is_some()
                        {
                            "cloud-mobile"
                        } else {
                            "direct"
                        }
            }
        };
        if !authorized {
            if !local
                && request.uri().path() == "/api/auth"
                && request.method() == axum::http::Method::GET
                && session.trusted_device
                && session.device_key.is_none()
                && let Some(key) = &result.key
            {
                let owner = owner.to_owned();
                result.confirmation = book.request_confirmation(&owner, key);
            }
            result.rejected = true;
            request.headers_mut().remove(header::COOKIE);
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::{
        rand::SystemRandom,
        signature::{ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair, KeyPair},
    };
    #[test]
    fn proof_binds_path_query_origin_method_epoch_and_single_use() {
        let proofs = Proofs::default();
        let id = Uuid::new_v4();
        let rng = SystemRandom::new();
        let alg = &ECDSA_P256_SHA256_FIXED_SIGNING;
        let private = EcdsaKeyPair::generate_pkcs8(alg, &rng).unwrap();
        let key = EcdsaKeyPair::from_pkcs8(alg, private.as_ref(), &rng).unwrap();
        let public = URL_SAFE_NO_PAD.encode(key.public_key().as_ref());
        let nonce = URL_SAFE_NO_PAD.encode([4u8; 16]);
        let origin = "https://192.168.10.2:8787";
        let path = "/api/auth?full=1";
        let stamp = proofs.now();
        let signed = format!(
            "cmb-device-v1\n{}\n{origin}\nGET\n{path}\n{stamp}\n{nonce}",
            id.simple()
        );
        let sig = key.sign(&rng, signed.as_bytes()).unwrap();
        let raw = format!(
            "v1.{public}.{stamp}.{nonce}.{}",
            URL_SAFE_NO_PAD.encode(sig.as_ref())
        );
        assert!(
            proofs
                .verify(&raw, id, origin, "GET", "/api/auth")
                .is_none()
        );
        assert!(proofs.verify(&raw, id, origin, "POST", path).is_none());
        assert!(
            proofs
                .verify(&raw, id, "https://192.168.10.3:8787", "GET", path)
                .is_none()
        );
        assert!(
            proofs
                .verify(&raw, Uuid::new_v4(), origin, "GET", path)
                .is_none()
        );
        assert_eq!(proofs.verify(&raw, id, origin, "GET", path), Some(public));
        assert!(proofs.verify(&raw, id, origin, "GET", path).is_none());
    }
}
