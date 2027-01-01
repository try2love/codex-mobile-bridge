use std::{
    collections::BTreeMap,
    fmt,
    time::{Duration, Instant},
};
use url::Url;
use uuid::Uuid;
use zeroize::Zeroizing;

const LOGIN_TTL: Duration = Duration::from_secs(10 * 60);
const OFFICIAL_ORIGIN: &str = "https://zcode.z.ai";
const MAX_URL_BYTES: usize = 16_384;
const MAX_PROVIDER_BYTES: usize = 32;
const MAX_STATE_BYTES: usize = 8_192;
const MAX_CODE_BYTES: usize = MAX_URL_BYTES;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LoginError {
    InvalidProvider,
    InvalidAuthorizationRequest,
    InvalidRedirect,
    InvalidCallback,
    CallbackTooLarge,
    MissingChallenge,
    AlreadyConsumed,
    Expired,
    StateMismatch,
    CodeInvalid,
    UnknownQuery,
    RedirectQueryMismatch,
    Cancelled,
}

impl fmt::Display for LoginError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::InvalidProvider => "ZCode 登录 provider 无效。",
            Self::InvalidAuthorizationRequest => "ZCode 官方授权入口无效。",
            Self::InvalidRedirect => "ZCode 登录回调地址无效。",
            Self::InvalidCallback => "ZCode 登录回执无效。",
            Self::CallbackTooLarge => "ZCode 登录回执超出大小限制。",
            Self::MissingChallenge => "ZCode 登录流程不存在。",
            Self::AlreadyConsumed => "ZCode 登录回执已经使用。",
            Self::Expired => "ZCode 登录流程已过期。",
            Self::StateMismatch => "ZCode 登录回执状态不匹配。",
            Self::CodeInvalid => "ZCode 登录授权码无效。",
            Self::UnknownQuery => "ZCode 登录回执包含不支持的参数。",
            Self::RedirectQueryMismatch => "ZCode 登录回执固定参数与本次授权不匹配。",
            Self::Cancelled => "ZCode 登录流程已取消。",
        })
    }
}

impl std::error::Error for LoginError {}

/// Only the fields needed by the login window cross the IPC boundary.
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BrowserSession {
    version: u8,
    revision: String,
    provider: String,
    user_id: String,
    name: String,
    zcode_jwt_token: Zeroizing<String>,
}

impl BrowserSession {
    pub fn into_login(self) -> Result<(crate::OfficialJwt, String, String), LoginError> {
        validate_provider(&self.provider)?;
        if self.version != 1
            || self.revision.trim().is_empty()
            || matches!(self.user_id.trim(), "" | "unknown")
            || self.name.len() > 512
            || self.name.chars().any(char::is_control)
        {
            return Err(LoginError::InvalidCallback);
        }
        let jwt = crate::OfficialJwt::from_secret(self.zcode_jwt_token)
            .map_err(|_| LoginError::InvalidCallback)?;
        Ok((jwt, self.provider, self.name))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum AuthorizationService {
    Zai,
    BigModel,
}

pub struct AuthorizationRequest {
    service: AuthorizationService,
    url: Zeroizing<String>,
    state: Zeroizing<String>,
    redirect: ValidatedRedirect,
}

impl AuthorizationRequest {
    pub fn parse(value: &str) -> Result<Self, LoginError> {
        if value.is_empty() || value.len() > MAX_URL_BYTES || value.chars().any(char::is_control) {
            return Err(LoginError::InvalidAuthorizationRequest);
        }
        let url = Url::parse(value).map_err(|_| LoginError::InvalidAuthorizationRequest)?;
        if url.scheme() != "https"
            || has_user_info(value)
            || !url.username().is_empty()
            || url.password().is_some()
            || url.fragment().is_some()
        {
            return Err(LoginError::InvalidAuthorizationRequest);
        }
        let origin = url.origin().ascii_serialization();
        let (service, redirect_key) = match (origin.as_str(), url.path()) {
            ("https://chat.z.ai" | "https://zchat.z.ai", "/api/oauth/authorize") => {
                (AuthorizationService::Zai, "redirect_uri")
            }
            ("https://bigmodel.cn" | "https://open.bigmodel.cn", "/login") => {
                (AuthorizationService::BigModel, "redirect")
            }
            _ => return Err(LoginError::InvalidAuthorizationRequest),
        };
        let mut query = query_map(&url);
        let state = query
            .remove("state")
            .filter(|values| values.len() == 1)
            .and_then(|mut values| values.pop())
            .ok_or(LoginError::InvalidAuthorizationRequest)?;
        validate_state(&state).map_err(|_| LoginError::InvalidAuthorizationRequest)?;
        let redirect_uri = query
            .remove(redirect_key)
            .filter(|values| values.len() == 1)
            .and_then(|mut values| values.pop())
            .ok_or(LoginError::InvalidAuthorizationRequest)?;
        let redirect = validate_redirect(&redirect_uri)
            .map_err(|_| LoginError::InvalidAuthorizationRequest)?;
        Ok(Self {
            service,
            url: Zeroizing::new(url.to_string()),
            state: Zeroizing::new(state),
            redirect,
        })
    }

    #[allow(dead_code)]
    pub(crate) fn authorization_url_for_open(&self) -> &str {
        self.url.as_str()
    }
}

impl fmt::Debug for AuthorizationRequest {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("AuthorizationRequest")
            .field("service", &self.service)
            .field("url", &"[redacted]")
            .field("state", &"[redacted]")
            .field("redirect_origin", &self.redirect.origin)
            .field("redirect_path", &self.redirect.path)
            .finish()
    }
}

pub struct LoginChallenge {
    provider: String,
    flow_id: Uuid,
    redirect_origin: String,
    redirect_path: String,
    redirect_query: BTreeMap<String, Vec<String>>,
    link_generation: u64,
    state: Zeroizing<String>,
    expires_at: Instant,
}

impl LoginChallenge {
    pub fn flow_id(&self) -> Uuid {
        self.flow_id
    }

    pub fn provider(&self) -> &str {
        &self.provider
    }

    pub fn redirect_origin(&self) -> &str {
        &self.redirect_origin
    }

    pub fn redirect_path(&self) -> &str {
        &self.redirect_path
    }

    pub fn link_generation(&self) -> u64 {
        self.link_generation
    }

    pub fn is_expired(&self, now: Instant) -> bool {
        now >= self.expires_at
    }

    pub fn state_redacted(&self) -> &'static str {
        "[redacted]"
    }
}

impl fmt::Debug for LoginChallenge {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("LoginChallenge")
            .field("provider", &self.provider)
            .field("flow_id", &self.flow_id)
            .field("redirect_origin", &self.redirect_origin)
            .field("redirect_path", &self.redirect_path)
            .field("link_generation", &self.link_generation)
            .field("state", &"[redacted]")
            .field("expires_at", &self.expires_at)
            .finish()
    }
}

pub struct AuthorizationReceipt {
    provider: String,
    flow_id: Uuid,
    redirect_origin: String,
    redirect_path: String,
    link_generation: u64,
    callback_url: Option<Zeroizing<String>>,
}

pub struct LocalStorageReceipt {
    provider: String,
    flow_id: Uuid,
    link_generation: u64,
}

impl LocalStorageReceipt {
    pub fn provider(&self) -> &str {
        &self.provider
    }

    pub fn flow_id(&self) -> Uuid {
        self.flow_id
    }

    pub fn link_generation(&self) -> u64 {
        self.link_generation
    }
}

impl fmt::Debug for LocalStorageReceipt {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("LocalStorageReceipt")
            .field("provider", &self.provider)
            .field("flow_id", &self.flow_id)
            .field("link_generation", &self.link_generation)
            .finish()
    }
}

impl AuthorizationReceipt {
    pub fn flow_id(&self) -> Uuid {
        self.flow_id
    }

    pub fn provider(&self) -> &str {
        &self.provider
    }

    pub fn redirect_origin(&self) -> &str {
        &self.redirect_origin
    }

    pub fn redirect_path(&self) -> &str {
        &self.redirect_path
    }

    pub fn link_generation(&self) -> u64 {
        self.link_generation
    }

    #[allow(dead_code)]
    pub(crate) fn take_callback_url_for_completion(
        &mut self,
    ) -> Result<Zeroizing<String>, LoginError> {
        self.callback_url.take().ok_or(LoginError::AlreadyConsumed)
    }
}

impl fmt::Debug for AuthorizationReceipt {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("AuthorizationReceipt")
            .field("provider", &self.provider)
            .field("flow_id", &self.flow_id)
            .field("redirect_origin", &self.redirect_origin)
            .field("redirect_path", &self.redirect_path)
            .field("link_generation", &self.link_generation)
            .field("callback_url", &"[redacted]")
            .finish()
    }
}

struct PendingChallenge {
    challenge: LoginChallenge,
    local_storage_capture: bool,
}

#[derive(Default)]
pub struct LoginFlowGuard {
    pending: Option<PendingChallenge>,
    consumed: bool,
    cancelled: bool,
}

impl LoginFlowGuard {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn begin_from_authorization(
        &mut self,
        provider: &str,
        request: &AuthorizationRequest,
        link_generation: u64,
        now: Instant,
    ) -> Result<LoginChallenge, LoginError> {
        validate_provider(provider)?;
        let matches_service = match request.service {
            AuthorizationService::Zai => matches!(provider, "zai" | "zai_cn"),
            AuthorizationService::BigModel => provider == "bigmodel",
        };
        if !matches_service {
            return Err(LoginError::InvalidAuthorizationRequest);
        }
        let expires_at = now
            .checked_add(LOGIN_TTL)
            .ok_or(LoginError::InvalidRedirect)?;
        let challenge = LoginChallenge {
            provider: provider.to_owned(),
            flow_id: Uuid::new_v4(),
            redirect_origin: request.redirect.origin.clone(),
            redirect_path: request.redirect.path.clone(),
            redirect_query: request.redirect.query.clone(),
            link_generation,
            state: Zeroizing::new(request.state.as_str().to_owned()),
            expires_at,
        };
        self.pending = Some(PendingChallenge {
            challenge: challenge.clone_for_guard(),
            local_storage_capture: false,
        });
        self.consumed = false;
        self.cancelled = false;
        Ok(challenge)
    }

    pub fn begin_local_storage_capture(
        &mut self,
        link_generation: u64,
        now: Instant,
    ) -> Result<LoginChallenge, LoginError> {
        let expires_at = now
            .checked_add(LOGIN_TTL)
            .ok_or(LoginError::InvalidRedirect)?;
        let challenge = LoginChallenge {
            provider: "embedded".into(),
            flow_id: Uuid::new_v4(),
            redirect_origin: OFFICIAL_ORIGIN.into(),
            redirect_path: crate::link::REMOTE_PATH.into(),
            redirect_query: BTreeMap::new(),
            link_generation,
            state: Zeroizing::new(String::new()),
            expires_at,
        };
        self.pending = Some(PendingChallenge {
            challenge: challenge.clone_for_guard(),
            local_storage_capture: true,
        });
        self.consumed = false;
        self.cancelled = false;
        Ok(challenge)
    }

    pub fn cancel(&mut self, flow_id: Uuid) -> bool {
        let matches = self
            .pending
            .as_ref()
            .is_some_and(|pending| pending.challenge.flow_id == flow_id);
        if matches {
            self.pending = None;
            self.consumed = false;
            self.cancelled = true;
        }
        matches
    }

    pub fn consume_callback(
        &mut self,
        value: &str,
        now: Instant,
    ) -> Result<AuthorizationReceipt, LoginError> {
        let expired = self
            .pending
            .as_ref()
            .map(|pending| now >= pending.challenge.expires_at)
            .ok_or(if self.consumed {
                LoginError::AlreadyConsumed
            } else if self.cancelled {
                LoginError::Cancelled
            } else {
                LoginError::MissingChallenge
            })?;
        if expired {
            self.pending = None;
            return Err(LoginError::Expired);
        }
        let pending = self
            .pending
            .as_ref()
            .expect("pending challenge was checked");
        if pending.local_storage_capture {
            return Err(LoginError::InvalidCallback);
        }
        if value.len() > MAX_URL_BYTES {
            return Err(LoginError::CallbackTooLarge);
        }
        let url = Url::parse(value.trim()).map_err(|_| LoginError::InvalidCallback)?;
        if url.scheme() != "https"
            || has_user_info(value)
            || !url.username().is_empty()
            || url.password().is_some()
            || url.fragment().is_some()
            || url.origin().ascii_serialization() != pending.challenge.redirect_origin
            || url.path() != pending.challenge.redirect_path
        {
            return Err(LoginError::InvalidCallback);
        }

        let mut state = None;
        let mut query = query_map(&url);
        if let Some(values) = query.remove("state") {
            if values.len() != 1 {
                return Err(LoginError::InvalidCallback);
            }
            state = values.into_iter().next();
        }
        let state = Zeroizing::new(state.ok_or(LoginError::InvalidCallback)?);
        validate_state(&state)?;
        if state.as_str() != pending.challenge.state.as_str() {
            return Err(LoginError::StateMismatch);
        }
        let code_values = query.remove("code");
        let auth_code_values = query.remove("authCode");
        let code = match (code_values, auth_code_values) {
            (Some(values), None) | (None, Some(values)) if values.len() == 1 => values
                .into_iter()
                .next()
                .ok_or(LoginError::InvalidCallback)?,
            (Some(_), None) | (None, Some(_)) | (Some(_), Some(_)) => {
                return Err(LoginError::InvalidCallback);
            }
            (None, None) => return Err(LoginError::InvalidCallback),
        };
        let code = Zeroizing::new(code);
        validate_code(&code)?;
        if query != pending.challenge.redirect_query {
            if query
                .keys()
                .any(|key| !pending.challenge.redirect_query.contains_key(key))
            {
                return Err(LoginError::UnknownQuery);
            }
            return Err(LoginError::RedirectQueryMismatch);
        }

        let pending = self.pending.take().expect("pending challenge was checked");
        self.consumed = true;
        Ok(AuthorizationReceipt {
            provider: pending.challenge.provider,
            flow_id: pending.challenge.flow_id,
            redirect_origin: pending.challenge.redirect_origin,
            redirect_path: pending.challenge.redirect_path,
            link_generation: pending.challenge.link_generation,
            callback_url: Some(Zeroizing::new(url.to_string())),
        })
    }

    pub fn consume_local_storage_capture(
        &mut self,
        flow_id: Uuid,
        provider: &str,
        link_generation: u64,
        now: Instant,
    ) -> Result<LocalStorageReceipt, LoginError> {
        let expired = self
            .pending
            .as_ref()
            .map(|pending| now >= pending.challenge.expires_at)
            .ok_or(if self.consumed {
                LoginError::AlreadyConsumed
            } else if self.cancelled {
                LoginError::Cancelled
            } else {
                LoginError::MissingChallenge
            })?;
        if expired {
            self.pending = None;
            return Err(LoginError::Expired);
        }
        let pending = self
            .pending
            .as_ref()
            .expect("pending challenge was checked");
        if !pending.local_storage_capture
            || pending.challenge.flow_id != flow_id
            || pending.challenge.link_generation != link_generation
        {
            return Err(LoginError::StateMismatch);
        }
        validate_provider(provider)?;
        let pending = self.pending.take().expect("pending challenge was checked");
        self.consumed = true;
        Ok(LocalStorageReceipt {
            provider: provider.to_owned(),
            flow_id: pending.challenge.flow_id,
            link_generation: pending.challenge.link_generation,
        })
    }
}

impl LoginChallenge {
    fn clone_for_guard(&self) -> Self {
        Self {
            provider: self.provider.clone(),
            flow_id: self.flow_id,
            redirect_origin: self.redirect_origin.clone(),
            redirect_path: self.redirect_path.clone(),
            redirect_query: self.redirect_query.clone(),
            link_generation: self.link_generation,
            state: Zeroizing::new(self.state.as_str().to_owned()),
            expires_at: self.expires_at,
        }
    }
}

struct ValidatedRedirect {
    origin: String,
    path: String,
    query: BTreeMap<String, Vec<String>>,
}

fn validate_provider(value: &str) -> Result<(), LoginError> {
    if value.len() > MAX_PROVIDER_BYTES || !matches!(value, "zai" | "zai_cn" | "bigmodel") {
        return Err(LoginError::InvalidProvider);
    }
    Ok(())
}

fn validate_redirect(value: &str) -> Result<ValidatedRedirect, LoginError> {
    if value.is_empty() || value.len() > MAX_URL_BYTES || value.chars().any(char::is_control) {
        return Err(LoginError::InvalidRedirect);
    }
    let (url, _, _) =
        crate::link::parse_remote_url(value).map_err(|_| LoginError::InvalidRedirect)?;
    if url
        .query_pairs()
        .any(|(_, value)| value.chars().any(char::is_control))
    {
        return Err(LoginError::InvalidRedirect);
    }
    Ok(ValidatedRedirect {
        origin: url.origin().ascii_serialization(),
        path: url.path().to_owned(),
        query: query_map(&url),
    })
}

fn has_user_info(value: &str) -> bool {
    let Some((scheme, rest)) = value.split_once(':') else {
        return false;
    };
    if !scheme.eq_ignore_ascii_case("https") {
        return false;
    }
    let authority = rest
        .trim_start_matches(['/', '\\'])
        .split(['/', '\\', '?', '#'])
        .next()
        .unwrap_or_default();
    authority.contains('@')
}

fn query_map(url: &Url) -> BTreeMap<String, Vec<String>> {
    let mut query = BTreeMap::<String, Vec<String>>::new();
    for (key, value) in url.query_pairs() {
        query
            .entry(key.into_owned())
            .or_default()
            .push(value.into_owned());
    }
    query
}

fn validate_state(value: &str) -> Result<(), LoginError> {
    if value.is_empty() || value.len() > MAX_STATE_BYTES || value.chars().any(char::is_control) {
        return Err(LoginError::InvalidCallback);
    }
    Ok(())
}

fn validate_code(value: &str) -> Result<(), LoginError> {
    if value.trim().is_empty()
        || value.len() > MAX_CODE_BYTES
        || value.chars().any(char::is_control)
    {
        return Err(LoginError::CodeInvalid);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{AuthorizationReceipt, AuthorizationRequest, LoginError, LoginFlowGuard};
    use std::time::{Duration, Instant};
    use url::Url;
    use uuid::Uuid;

    const ORIGIN: &str = "https://zcode.z.ai";
    const PATH: &str = "/remote/v4";
    const STATE: &str = "state-fixture-123";
    const CODE: &str = "code-fixture-456";
    const FIXED_QUERY: &str = "sid=bridge&mid=desktop";
    const REDIRECT_URI: &str = "https://zcode.z.ai/remote/v4?sid=bridge&mid=desktop";

    fn authorization_url(
        endpoint: &str,
        redirect_key: &str,
        state: &str,
        redirect_uri: &str,
    ) -> String {
        let mut url = Url::parse(endpoint).unwrap();
        url.query_pairs_mut()
            .append_pair("state", state)
            .append_pair(redirect_key, redirect_uri)
            .append_pair("client_id", "synthetic-client");
        url.to_string()
    }

    fn authorization_request(
        provider: &str,
        state: &str,
        redirect_uri: &str,
    ) -> AuthorizationRequest {
        let (endpoint, redirect_key) = match provider {
            "bigmodel" => ("https://bigmodel.cn/login", "redirect"),
            "zai_cn" => ("https://zchat.z.ai/api/oauth/authorize", "redirect_uri"),
            _ => ("https://chat.z.ai/api/oauth/authorize", "redirect_uri"),
        };
        AuthorizationRequest::parse(&authorization_url(
            endpoint,
            redirect_key,
            state,
            redirect_uri,
        ))
        .unwrap()
    }

    fn guard(now: Instant) -> (LoginFlowGuard, super::LoginChallenge) {
        let request = authorization_request("zai", STATE, REDIRECT_URI);
        let mut guard = LoginFlowGuard::new();
        let challenge = guard
            .begin_from_authorization("zai", &request, 7, now)
            .expect("fixture challenge should be valid");
        (guard, challenge)
    }

    fn callback(state: &str, code: &str) -> String {
        format!("{ORIGIN}{PATH}?{FIXED_QUERY}&state={state}&code={code}")
    }

    fn callback_with_auth_code(state: &str, code: &str) -> String {
        format!("{ORIGIN}{PATH}?{FIXED_QUERY}&state={state}&authCode={code}")
    }

    #[test]
    fn challenge_redacts_state_and_receipt_redacts_code() {
        let now = Instant::now();
        let (mut guard, challenge) = guard(now);
        assert_eq!(challenge.state_redacted(), "[redacted]");
        assert!(!format!("{challenge:?}").contains(STATE));
        let mut receipt = guard
            .consume_callback(&callback(STATE, CODE), now + Duration::from_secs(1))
            .unwrap();
        assert_eq!(receipt.provider(), "zai");
        assert_eq!(receipt.flow_id(), challenge.flow_id());
        assert_eq!(receipt.redirect_origin(), ORIGIN);
        assert_eq!(receipt.redirect_path(), PATH);
        assert_eq!(receipt.link_generation(), 7);
        assert!(!format!("{receipt:?}").contains(CODE));
        assert!(!format!("{receipt:?}").contains(STATE));
        assert_eq!(
            receipt.take_callback_url_for_completion().unwrap().as_str(),
            callback(STATE, CODE)
        );
        assert!(matches!(
            receipt.take_callback_url_for_completion(),
            Err(LoginError::AlreadyConsumed)
        ));
    }

    #[test]
    fn callback_preserves_exact_redirect_query_and_accepts_either_code_key() {
        let now = Instant::now();
        let (mut first_guard, _) = guard(now);
        let mut receipt = first_guard
            .consume_callback(&callback_with_auth_code(STATE, CODE), now)
            .unwrap();
        assert_eq!(
            receipt.take_callback_url_for_completion().unwrap().as_str(),
            callback_with_auth_code(STATE, CODE)
        );

        let (mut second_guard, _) = guard(now);
        let value = format!("{ORIGIN}{PATH}?mid=desktop&sid=bridge&state={STATE}&code={CODE}");
        let mut receipt = second_guard.consume_callback(&value, now).unwrap();
        assert_eq!(
            receipt.take_callback_url_for_completion().unwrap().as_str(),
            value
        );
    }

    #[test]
    fn callback_rejects_changed_or_missing_fixed_query_and_ambiguous_codes() {
        let now = Instant::now();
        for value in [
            format!("{ORIGIN}{PATH}?sid=bridge&state={STATE}&code={CODE}"),
            format!("{ORIGIN}{PATH}?sid=other&mid=desktop&state={STATE}&code={CODE}"),
            format!("{ORIGIN}{PATH}?sid=bridge&mid=desktop&extra=x&state={STATE}&code={CODE}"),
            format!("{ORIGIN}{PATH}?{FIXED_QUERY}&state={STATE}&code={CODE}&authCode=second"),
            format!("{ORIGIN}{PATH}?{FIXED_QUERY}&state={STATE}&authCode=first&authCode=second"),
            format!("{ORIGIN}{PATH}?{FIXED_QUERY}&state={STATE}&code=%20%20"),
        ] {
            let (mut guard, _) = guard(now);
            assert!(
                guard.consume_callback(&value, now).is_err(),
                "accepted {value}"
            );
        }
        let (mut missing_guard, _) = guard(now);
        assert!(matches!(
            missing_guard.consume_callback(
                &format!("{ORIGIN}{PATH}?sid=bridge&state={STATE}&code={CODE}"),
                now
            ),
            Err(LoginError::RedirectQueryMismatch)
        ));
        let (mut unknown_guard, _) = guard(now);
        assert!(matches!(
            unknown_guard.consume_callback(
                &format!("{ORIGIN}{PATH}?{FIXED_QUERY}&extra=x&state={STATE}&code={CODE}"),
                now
            ),
            Err(LoginError::UnknownQuery)
        ));
    }

    #[test]
    fn callback_requires_exact_https_identity_and_query_allowlist() {
        let now = Instant::now();
        let (mut padded_guard, _) = guard(now);
        let padded = format!(" \n{}\n ", callback(STATE, CODE));
        assert!(padded_guard.consume_callback(&padded, now).is_ok());

        for value in [
            callback("wrong-state", CODE),
            callback(STATE, ""),
            format!("http://zcode.z.ai{PATH}?state={STATE}&code={CODE}"),
            format!("{ORIGIN}{PATH}/?state={STATE}&code={CODE}"),
            format!("https://user@zcode.z.ai{PATH}?state={STATE}&code={CODE}"),
            format!("https://@zcode.z.ai{PATH}?state={STATE}&code={CODE}"),
            format!("{ORIGIN}{PATH}?state={STATE}&code={CODE}#fragment"),
            format!("{ORIGIN}{PATH}?{FIXED_QUERY}&state={STATE}&code={CODE}&extra=1"),
            format!("{ORIGIN}{PATH}?{FIXED_QUERY}&state={STATE}&state=second&code={CODE}"),
            format!("{ORIGIN}{PATH}?{FIXED_QUERY}&state={STATE}&code={CODE}&code=second"),
        ] {
            let (mut guard, _) = guard(now);
            assert!(
                guard.consume_callback(&value, now).is_err(),
                "accepted {value}"
            );
        }
    }

    #[test]
    fn callback_is_one_use_and_expires_after_ten_minutes() {
        let now = Instant::now();
        let (mut active_guard, _) = guard(now);
        active_guard
            .consume_callback(&callback(STATE, CODE), now + Duration::from_secs(599))
            .unwrap();
        assert!(matches!(
            active_guard.consume_callback(&callback(STATE, CODE), now + Duration::from_secs(601)),
            Err(LoginError::AlreadyConsumed)
        ));

        let (mut expired, _) = guard(now);
        assert!(matches!(
            expired.consume_callback(&callback(STATE, CODE), now + Duration::from_secs(600)),
            Err(LoginError::Expired)
        ));
    }

    #[test]
    fn starting_a_new_generation_invalidates_the_previous_state() {
        let now = Instant::now();
        let mut guard = LoginFlowGuard::new();
        let previous_request = authorization_request("zai", STATE, REDIRECT_URI);
        let previous = guard
            .begin_from_authorization("zai", &previous_request, 7, now)
            .unwrap();
        let next_state = "new-state-fixture";
        let next_request = authorization_request("zai_cn", next_state, REDIRECT_URI);
        let challenge = guard
            .begin_from_authorization("zai_cn", &next_request, 8, now)
            .unwrap();
        assert_ne!(challenge.flow_id(), previous.flow_id());
        assert!(!guard.cancel(previous.flow_id()));
        assert_eq!(challenge.link_generation(), 8);
        assert!(matches!(
            guard.consume_callback(&callback(STATE, CODE), now),
            Err(LoginError::StateMismatch)
        ));
        let receipt = guard
            .consume_callback(&callback(next_state, CODE), now)
            .unwrap();
        assert_eq!(receipt.provider(), "zai_cn");
        assert_eq!(receipt.link_generation(), 8);
    }

    #[test]
    fn cancel_is_bound_to_the_current_flow_and_invalidates_its_state() {
        let now = Instant::now();
        let (mut guard, challenge) = guard(now);
        assert!(guard.cancel(challenge.flow_id()));
        assert!(!guard.cancel(challenge.flow_id()));
        assert!(matches!(
            guard.consume_callback(&callback(STATE, CODE), now),
            Err(LoginError::Cancelled)
        ));

        let next_state = "next-state-fixture";
        let next_request = authorization_request("zai", next_state, REDIRECT_URI);
        let next = guard
            .begin_from_authorization("zai", &next_request, 8, now)
            .unwrap();
        assert!(!guard.cancel(challenge.flow_id()));
        let receipt = guard
            .consume_callback(&callback(next_state, CODE), now)
            .unwrap();
        assert_eq!(receipt.flow_id(), next.flow_id());
    }

    #[test]
    fn rejected_callback_does_not_consume_the_current_challenge() {
        let now = Instant::now();
        let (mut guard, _) = guard(now);
        assert!(matches!(
            guard.consume_callback(&callback("wrong-state", CODE), now),
            Err(LoginError::StateMismatch)
        ));
        let mut receipt = guard.consume_callback(&callback(STATE, CODE), now).unwrap();
        assert!(matches!(
            guard.consume_callback(&callback(STATE, CODE), now),
            Err(LoginError::AlreadyConsumed)
        ));
        assert_eq!(
            receipt.take_callback_url_for_completion().unwrap().as_str(),
            callback(STATE, CODE)
        );
        assert!(matches!(
            receipt.take_callback_url_for_completion(),
            Err(LoginError::AlreadyConsumed)
        ));
    }

    #[test]
    fn browser_session_requires_the_current_projection() {
        use serde_json::{Value, json};
        let current = json!({"version":1,"revision":"r1","provider":"zai_cn","userId":"u1",
                             "name":"Fixture","zcodeJwtToken":"fixture.jwt"});
        let decode = |value| {
            serde_json::from_value::<super::BrowserSession>(value)
                .ok()
                .and_then(|session| session.into_login().ok())
        };
        let (jwt, provider, name) = decode(current.clone()).unwrap();
        assert!(jwt.with_secret(|value| value == "fixture.jwt"));
        assert_eq!(provider, "zai_cn");
        assert_eq!(name, "Fixture");
        for field in current.as_object().unwrap().keys() {
            let mut incomplete = current.clone();
            incomplete.as_object_mut().unwrap().remove(field);
            assert!(decode(incomplete).is_none(), "missing {field}");
        }
        for (key, bad) in [
            ("version", json!(0)),
            ("version", json!(2)),
            ("version", json!("1")),
            ("userId", json!("unknown")),
            ("revision", json!(" ")),
            ("provider", json!("other")),
            ("zcodeJwtToken", Value::Null),
            ("jwt", json!("old.jwt")),
        ] {
            let mut invalid = current.clone();
            invalid[key] = bad;
            assert!(decode(invalid).is_none(), "invalid {key}");
        }
    }

    #[test]
    fn authorization_request_validates_official_entry_points_and_state() {
        let now = Instant::now();
        for provider in ["zai", "zai_cn", "bigmodel"] {
            let request = authorization_request(provider, STATE, REDIRECT_URI);
            assert!(!format!("{request:?}").contains(STATE));
            assert!(request.authorization_url_for_open().contains(STATE));
            let mut guard = LoginFlowGuard::new();
            let challenge = guard
                .begin_from_authorization(provider, &request, 7, now)
                .unwrap();
            assert_eq!(challenge.provider(), provider);
        }

        let valid = authorization_url(
            "https://chat.z.ai/api/oauth/authorize",
            "redirect_uri",
            STATE,
            REDIRECT_URI,
        );
        let mut duplicate_state = Url::parse(&valid).unwrap();
        duplicate_state
            .query_pairs_mut()
            .append_pair("state", "second-state");
        let mut duplicate_redirect = Url::parse(&valid).unwrap();
        duplicate_redirect
            .query_pairs_mut()
            .append_pair("redirect_uri", REDIRECT_URI);
        let empty_userinfo = authorization_url(
            "https://chat.z.ai/api/oauth/authorize",
            "redirect_uri",
            STATE,
            REDIRECT_URI,
        )
        .replacen("https://chat.z.ai/", "https://@chat.z.ai/", 1);
        for value in [
            authorization_url(
                "http://chat.z.ai/api/oauth/authorize",
                "redirect_uri",
                STATE,
                REDIRECT_URI,
            ),
            authorization_url(
                "https://evil.test/api/oauth/authorize",
                "redirect_uri",
                STATE,
                REDIRECT_URI,
            ),
            authorization_url(
                "https://chat.z.ai/wrong",
                "redirect_uri",
                STATE,
                REDIRECT_URI,
            ),
            authorization_url(
                "https://chat.z.ai/api/oauth/authorize",
                "redirect_uri",
                STATE,
                "https://evil.test/remote/v4",
            ),
            format!("{valid}&state=second-state"),
            duplicate_state.to_string(),
            duplicate_redirect.to_string(),
            format!("{valid}#fragment"),
            empty_userinfo,
        ] {
            assert!(
                AuthorizationRequest::parse(&value).is_err(),
                "accepted {value}"
            );
        }

        for redirect in [
            "https://zcode.z.ai/web-remote/callback?sid=s&mid=m",
            "https://zcode.z.ai/api/v1/oauth/cli/callback/zai",
            "https://zcode.z.ai/api/v1/oauth/cli/callback/zai_cn",
            "https://zcode.z.ai/remote/v4?sid=s&mid=m&sid=duplicate",
            "https://zcode.z.ai/remote/v4?sid=s&mid=m&legacy=1",
        ] {
            let request = authorization_url(
                "https://chat.z.ai/api/oauth/authorize",
                "redirect_uri",
                STATE,
                redirect,
            );
            assert!(AuthorizationRequest::parse(&request).is_err());
        }

        let long_state = "s".repeat(8_192);
        assert!(
            AuthorizationRequest::parse(&authorization_url(
                "https://open.bigmodel.cn/login",
                "redirect",
                &long_state,
                REDIRECT_URI,
            ))
            .is_ok()
        );
        assert!(
            AuthorizationRequest::parse(&authorization_url(
                "https://open.bigmodel.cn/login",
                "redirect",
                &"s".repeat(8_193),
                REDIRECT_URI,
            ))
            .is_err()
        );

        let request = authorization_request("zai", STATE, REDIRECT_URI);
        let mut guard = LoginFlowGuard::new();
        assert!(matches!(
            guard.begin_from_authorization("bigmodel", &request, 1, now),
            Err(LoginError::InvalidAuthorizationRequest)
        ));
    }

    #[test]
    fn local_storage_capture_is_flow_bound_single_use_and_provider_validated() {
        let now = Instant::now();
        let mut guard = LoginFlowGuard::new();
        let challenge = guard.begin_local_storage_capture(9, now).unwrap();
        assert_eq!(challenge.provider(), "embedded");
        assert_eq!(challenge.link_generation(), 9);
        assert!(matches!(
            guard.consume_local_storage_capture(Uuid::new_v4(), "zai", 9, now),
            Err(LoginError::StateMismatch)
        ));
        assert!(matches!(
            guard.consume_local_storage_capture(challenge.flow_id(), "unknown", 9, now),
            Err(LoginError::InvalidProvider)
        ));
        let receipt = guard
            .consume_local_storage_capture(challenge.flow_id(), "zai_cn", 9, now)
            .unwrap();
        assert_eq!(receipt.provider(), "zai_cn");
        assert_eq!(receipt.flow_id(), challenge.flow_id());
        assert_eq!(receipt.link_generation(), 9);
        assert!(matches!(
            guard.consume_local_storage_capture(challenge.flow_id(), "zai_cn", 9, now),
            Err(LoginError::AlreadyConsumed)
        ));
    }

    #[test]
    fn local_storage_capture_cancel_and_expiry_fail_closed() {
        let now = Instant::now();
        let mut guard = LoginFlowGuard::new();
        let challenge = guard.begin_local_storage_capture(4, now).unwrap();
        assert!(guard.cancel(challenge.flow_id()));
        assert!(matches!(
            guard.consume_local_storage_capture(challenge.flow_id(), "zai", 4, now),
            Err(LoginError::Cancelled)
        ));

        let challenge = guard.begin_local_storage_capture(5, now).unwrap();
        assert!(matches!(
            guard.consume_local_storage_capture(
                challenge.flow_id(),
                "zai",
                5,
                now + Duration::from_secs(10 * 60)
            ),
            Err(LoginError::Expired)
        ));
        let challenge = guard.begin_local_storage_capture(6, now).unwrap();
        assert!(matches!(
            guard.consume_local_storage_capture(challenge.flow_id(), "zai", 5, now),
            Err(LoginError::StateMismatch)
        ));
    }

    #[test]
    fn authorization_receipt_has_no_public_secret_serialization() {
        let now = Instant::now();
        let (mut active_guard, _) = guard(now);
        let receipt: AuthorizationReceipt = active_guard
            .consume_callback(&callback(STATE, CODE), now)
            .unwrap();
        assert!(!format!("{receipt:?}").contains(CODE));
    }

    #[test]
    fn begin_rejects_unapproved_provider() {
        let now = Instant::now();
        let request = authorization_request("zai", STATE, REDIRECT_URI);
        let mut guard = LoginFlowGuard::new();
        assert!(matches!(
            guard.begin_from_authorization("other", &request, 1, now),
            Err(LoginError::InvalidProvider)
        ));
    }

    #[test]
    fn callback_rejects_oversized_state_code_and_url() {
        let now = Instant::now();
        let (mut active_guard, _) = guard(now);
        assert!(matches!(
            active_guard.consume_callback(&"x".repeat(16_385), now),
            Err(LoginError::CallbackTooLarge)
        ));
        let (mut state_guard, _) = guard(now);
        assert!(matches!(
            state_guard.consume_callback(&callback(&"s".repeat(8_193), CODE), now),
            Err(LoginError::InvalidCallback)
        ));
        let (mut state_guard, _) = guard(now);
        assert!(matches!(
            state_guard.consume_callback(&callback(STATE, &"c".repeat(16_385)), now),
            Err(LoginError::CallbackTooLarge)
        ));
    }
}
