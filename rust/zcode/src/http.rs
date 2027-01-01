use crate::RemoteLink;
use reqwest::redirect::Policy;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use std::fmt;
#[cfg(test)]
use std::net::IpAddr;
use std::time::{Duration, Instant};
use url::Url;
use zeroize::Zeroizing;

const OFFICIAL_ORIGIN: &str = "https://zcode.z.ai";
const MAX_RESPONSE_BYTES: usize = 1024 * 1024;
const MAX_JWT_BYTES: usize = 16_384;
const MAX_TIMEOUT: Duration = Duration::from_secs(180);

pub struct OfficialJwt {
    secret: Zeroizing<String>,
}

impl OfficialJwt {
    pub fn new(value: String) -> Result<Self, HttpError> {
        Self::from_secret(Zeroizing::new(value))
    }

    pub(crate) fn from_secret(secret: Zeroizing<String>) -> Result<Self, HttpError> {
        if secret.is_empty()
            || secret.len() > MAX_JWT_BYTES
            || !secret.bytes().all(|byte| (0x21..=0x7e).contains(&byte))
        {
            return Err(HttpError::AuthRequired);
        }
        Ok(Self { secret })
    }

    pub fn with_secret<T>(&self, operation: impl FnOnce(&str) -> T) -> T {
        operation(self.secret.as_str())
    }

    fn expose_secret(&self) -> &str {
        self.secret.as_str()
    }
}

pub struct TerminalTicket {
    token: Zeroizing<String>,
    sid: String,
    mid: String,
    expires_at: Instant,
}

impl TerminalTicket {
    pub fn sid(&self) -> &str {
        &self.sid
    }

    pub fn mid(&self) -> &str {
        &self.mid
    }

    pub fn expires_at(&self) -> Instant {
        self.expires_at
    }

    pub(crate) fn token_for_transport(&self) -> &str {
        self.token.as_str()
    }

    #[cfg(test)]
    pub(crate) fn synthetic(token: &str, sid: &str, mid: &str, ttl: Duration) -> Self {
        Self {
            token: Zeroizing::new(token.to_owned()),
            sid: sid.to_owned(),
            mid: mid.to_owned(),
            expires_at: Instant::now() + ttl,
        }
    }
}

pub struct OfficialHttp {
    client: reqwest::Client,
    origin: Url,
    timeout: Duration,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HttpError {
    InvalidTimeout,
    AuthRequired,
    InvalidLink,
    DeviceNotOwned,
    DeviceOffline,
    ApiRejected,
    InvalidResponse,
    ResponseTooLarge,
    InvalidTicket,
    Timeout,
    RequestFailed,
}

impl fmt::Display for HttpError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::InvalidTimeout => "ZCode 请求超时配置无效。",
            Self::AuthRequired => "ZCode 官方登录已失效或不可用。",
            Self::InvalidLink => "ZCode 官方远控链接身份无效。",
            Self::DeviceNotOwned => "ZCode 账号中没有唯一匹配的远控设备。",
            Self::DeviceOffline => "ZCode 远控设备当前离线。",
            Self::ApiRejected => "ZCode 官方服务拒绝了请求。",
            Self::InvalidResponse => "ZCode 官方服务响应格式无效。",
            Self::ResponseTooLarge => "ZCode 官方服务响应超出大小限制。",
            Self::InvalidTicket => "ZCode 官方服务返回的终端票据无效。",
            Self::Timeout => "ZCode 官方请求超时。",
            Self::RequestFailed => "ZCode 官方请求失败。",
        })
    }
}

impl std::error::Error for HttpError {}

impl OfficialHttp {
    pub fn new(timeout: Duration) -> Result<Self, HttpError> {
        let origin = Url::parse(OFFICIAL_ORIGIN).map_err(|_| HttpError::RequestFailed)?;
        Self::with_origin(origin, timeout, reqwest::Client::builder())
    }

    async fn prepare_with_deadline(
        &self,
        jwt: &OfficialJwt,
        link: &RemoteLink,
        local_mid: &str,
    ) -> Result<TerminalTicket, HttpError> {
        if !valid_identifier(&link.sid)
            || !valid_identifier(&link.mid)
            || link.require_local_mid(local_mid).is_err()
        {
            return Err(HttpError::InvalidLink);
        }

        let devices: Vec<RemoteDevice> = self.get_json(jwt, "/api/v1/remote/device").await?;
        let mut matches = devices
            .iter()
            .filter(|device| device.device_sid.as_deref() == Some(&link.sid))
            .filter(|device| device.device_mid.as_deref() == Some(&link.mid));
        let device = matches.next().ok_or(HttpError::DeviceNotOwned)?;
        if matches.next().is_some() {
            return Err(HttpError::DeviceNotOwned);
        }
        if device.online != Some(true) {
            return Err(HttpError::DeviceOffline);
        }

        let data: TicketResponse = self
            .post_json(jwt, "/api/v1/remote/token", r#"{"role":"terminal"}"#)
            .await?;
        let token = data.token.0;
        let expiry = data.expires_in;
        if !valid_ticket(&token) || expiry == 0 {
            return Err(HttpError::InvalidTicket);
        }
        let expires_at = Instant::now()
            .checked_add(Duration::from_secs(expiry))
            .ok_or(HttpError::InvalidTicket)?;

        Ok(TerminalTicket {
            token,
            sid: link.sid.clone(),
            mid: link.mid.clone(),
            expires_at,
        })
    }

    pub async fn prepare(
        &self,
        jwt: &OfficialJwt,
        link: &RemoteLink,
        local_mid: &str,
    ) -> Result<TerminalTicket, HttpError> {
        tokio::time::timeout(
            self.timeout,
            self.prepare_with_deadline(jwt, link, local_mid),
        )
        .await
        .map_err(|_| HttpError::Timeout)?
    }

    async fn get_json<T: DeserializeOwned>(
        &self,
        jwt: &OfficialJwt,
        path: &str,
    ) -> Result<T, HttpError> {
        let response = self
            .client
            .get(self.endpoint(path)?)
            .bearer_auth(jwt.expose_secret())
            .header(reqwest::header::CACHE_CONTROL, "no-store")
            .send()
            .await
            .map_err(map_request_error)?;
        decode_response(response).await
    }

    async fn post_json<T: DeserializeOwned>(
        &self,
        jwt: &OfficialJwt,
        path: &str,
        body: &'static str,
    ) -> Result<T, HttpError> {
        let response = self
            .client
            .post(self.endpoint(path)?)
            .bearer_auth(jwt.expose_secret())
            .header(reqwest::header::CACHE_CONTROL, "no-store")
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(body)
            .send()
            .await
            .map_err(map_request_error)?;
        decode_response(response).await
    }

    fn endpoint(&self, path: &str) -> Result<Url, HttpError> {
        self.origin.join(path).map_err(|_| HttpError::RequestFailed)
    }

    fn with_origin(
        origin: Url,
        timeout: Duration,
        builder: reqwest::ClientBuilder,
    ) -> Result<Self, HttpError> {
        if timeout.is_zero() || timeout > MAX_TIMEOUT {
            return Err(HttpError::InvalidTimeout);
        }
        let client = builder
            .timeout(timeout)
            .redirect(Policy::none())
            .build()
            .map_err(|_| HttpError::RequestFailed)?;
        Ok(Self {
            client,
            origin,
            timeout,
        })
    }

    #[cfg(test)]
    fn for_loopback_test(origin: Url, timeout: Duration) -> Result<Self, HttpError> {
        let is_loopback = origin
            .host_str()
            .and_then(|host| host.parse::<IpAddr>().ok())
            .is_some_and(|address| address.is_loopback());
        if origin.scheme() != "http" || !is_loopback {
            return Err(HttpError::RequestFailed);
        }
        Self::with_origin(origin, timeout, reqwest::Client::builder().no_proxy())
    }
}

#[derive(Deserialize)]
struct ApiResponse<T> {
    code: i64,
    data: T,
}

#[derive(Deserialize)]
struct RemoteDevice {
    device_sid: Option<String>,
    device_mid: Option<String>,
    online: Option<bool>,
}

#[derive(Deserialize)]
struct TicketResponse {
    token: SecretString,
    expires_in: u64,
}

struct SecretString(Zeroizing<String>);

impl<'de> Deserialize<'de> for SecretString {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        String::deserialize(deserializer).map(|value| Self(Zeroizing::new(value)))
    }
}

async fn decode_response<T: DeserializeOwned>(
    mut response: reqwest::Response,
) -> Result<T, HttpError> {
    if response.status() == reqwest::StatusCode::UNAUTHORIZED {
        return Err(HttpError::AuthRequired);
    }
    if !response.status().is_success() {
        return Err(HttpError::RequestFailed);
    }

    let mut body = Zeroizing::new(Vec::new());
    while let Some(chunk) = response.chunk().await.map_err(map_request_error)? {
        let new_length = body
            .len()
            .checked_add(chunk.len())
            .ok_or(HttpError::ResponseTooLarge)?;
        if new_length > MAX_RESPONSE_BYTES {
            return Err(HttpError::ResponseTooLarge);
        }
        body.extend_from_slice(&chunk);
    }

    let parsed: ApiResponse<T> =
        serde_json::from_slice(&body).map_err(|_| HttpError::InvalidResponse)?;
    if parsed.code != 0 {
        return Err(HttpError::ApiRejected);
    }
    Ok(parsed.data)
}

fn map_request_error(error: reqwest::Error) -> HttpError {
    if error.is_timeout() {
        HttpError::Timeout
    } else {
        HttpError::RequestFailed
    }
}

fn valid_identifier(value: &str) -> bool {
    !value.is_empty() && value.len() <= 128 && value.trim() == value
}

fn valid_ticket(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() == 22
        && bytes[..21]
            .iter()
            .all(|byte| byte.is_ascii_alphanumeric() || *byte == b'_' || *byte == b'-')
        && matches!(bytes[21], b'A' | b'Q' | b'g' | b'w')
}

#[cfg(test)]
mod tests {
    use super::{HttpError, OfficialHttp, OfficialJwt, TerminalTicket};
    use crate::{RemoteLink, parse_link};
    use std::net::SocketAddr;
    use std::time::Duration;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;
    use tokio::task::JoinHandle;
    use url::Url;

    const LINK: &str = "https://zcode.z.ai/remote/v4?sid=device-1&mid=machine-1";
    const JWT: &str = "synthetic-test-jwt";
    const TICKET: &str = "aaaaaaaaaaaaaaaaaaaaaA";

    struct TestServer {
        origin: Url,
        requests: JoinHandle<Vec<Vec<u8>>>,
    }

    async fn server(responses: Vec<(u16, Vec<u8>, Duration)>) -> TestServer {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address: SocketAddr = listener.local_addr().unwrap();
        let origin = Url::parse(&format!("http://{address}")).unwrap();
        let requests = tokio::spawn(async move {
            let mut captured = Vec::new();
            for (status, body, wait) in responses {
                let (mut stream, _) =
                    tokio::time::timeout(Duration::from_secs(5), listener.accept())
                        .await
                        .expect("loopback server did not receive the expected request")
                        .unwrap();
                let mut request = Vec::new();
                let mut chunk = [0u8; 4096];
                let (header_end, content_length) = loop {
                    let read = stream.read(&mut chunk).await.unwrap();
                    assert_ne!(read, 0);
                    request.extend_from_slice(&chunk[..read]);
                    if let Some(header_end) = find_bytes(&request, b"\r\n\r\n") {
                        let headers = String::from_utf8_lossy(&request[..header_end]);
                        let content_length = headers
                            .lines()
                            .find_map(|line| {
                                let (name, value) = line.split_once(':')?;
                                name.eq_ignore_ascii_case("content-length")
                                    .then(|| value.trim().parse::<usize>().ok())
                                    .flatten()
                            })
                            .unwrap_or(0);
                        if request.len() >= header_end + 4 + content_length {
                            break (header_end, content_length);
                        }
                    }
                };
                let _request_body = &request[header_end + 4..header_end + 4 + content_length];
                captured.push(request);
                if !wait.is_zero() {
                    tokio::time::sleep(wait).await;
                }
                let reason = match status {
                    200 => "OK",
                    302 => "Found",
                    401 => "Unauthorized",
                    _ => "Failure",
                };
                let response = format!(
                    "HTTP/1.1 {status} {reason}\r\nContent-Length: {}\r\nConnection: close\r\nLocation: /redirected\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(response.as_bytes()).await;
                let _ = stream.write_all(&body).await;
            }
            captured
        });
        TestServer { origin, requests }
    }

    fn find_bytes(source: &[u8], needle: &[u8]) -> Option<usize> {
        source
            .windows(needle.len())
            .position(|window| window == needle)
    }

    fn ok(data: &str) -> Vec<u8> {
        format!(r#"{{"code":0,"data":{data}}}"#).into_bytes()
    }

    fn devices(devices: &str) -> Vec<u8> {
        ok(devices)
    }

    fn matching_device(online: bool) -> String {
        format!(r#"[{{"device_sid":"device-1","device_mid":"machine-1","online":{online}}}]"#)
    }

    fn client(origin: Url, timeout: Duration) -> OfficialHttp {
        OfficialHttp::for_loopback_test(origin, timeout).unwrap()
    }

    fn link() -> RemoteLink {
        parse_link(LINK).unwrap()
    }

    fn ticket_response(ticket: &str, expires_in: u64) -> Vec<u8> {
        ok(&format!(
            r#"{{"token":"{ticket}","expires_in":{expires_in}}}"#
        ))
    }

    async fn two_response_server(device_data: String, ticket_data: Vec<u8>) -> TestServer {
        server(vec![
            (200, devices(&device_data), Duration::ZERO),
            (200, ticket_data, Duration::ZERO),
        ])
        .await
    }

    #[tokio::test]
    async fn checks_unique_online_owner_before_posting_a_fresh_terminal_ticket() {
        let server = two_response_server(matching_device(true), ticket_response(TICKET, 60)).await;
        let http = client(server.origin, Duration::from_secs(2));
        let jwt = OfficialJwt::new(JWT.to_owned()).unwrap();
        let ticket: TerminalTicket = http.prepare(&jwt, &link(), "machine-1").await.unwrap();
        let requests = server.requests.await.unwrap();

        assert_eq!(requests.len(), 2);
        assert!(String::from_utf8_lossy(&requests[0]).starts_with("GET /api/v1/remote/device "));
        assert!(String::from_utf8_lossy(&requests[1]).starts_with("POST /api/v1/remote/token "));
        assert!(String::from_utf8_lossy(&requests[1]).ends_with(r#"{"role":"terminal"}"#));
        assert!(requests.iter().all(|request| {
            String::from_utf8_lossy(request)
                .to_ascii_lowercase()
                .contains("authorization: bearer synthetic-test-jwt")
        }));
        assert_eq!(ticket.sid(), "device-1");
        assert_eq!(ticket.mid(), "machine-1");
        assert!(ticket.expires_at() > std::time::Instant::now());
        assert_eq!(ticket.token_for_transport(), TICKET);
    }

    #[tokio::test]
    async fn rejects_missing_duplicate_and_offline_owner_without_issuing_ticket() {
        for (data, expected) in [
            (
                r#"[{"device_sid":"other","device_mid":"machine-1","online":true}]"#,
                HttpError::DeviceNotOwned,
            ),
            (
                r#"[{"device_sid":"device-1","device_mid":"machine-1","online":true},{"device_sid":"device-1","device_mid":"machine-1","online":true}]"#,
                HttpError::DeviceNotOwned,
            ),
            (
                r#"[{"device_sid":"device-1","device_mid":"machine-1","online":false}]"#,
                HttpError::DeviceOffline,
            ),
        ] {
            let server = server(vec![(200, devices(data), Duration::ZERO)]).await;
            let http = client(server.origin, Duration::from_secs(2));
            let jwt = OfficialJwt::new(JWT.to_owned()).unwrap();
            assert_eq!(
                take_error(http.prepare(&jwt, &link(), "machine-1").await),
                expected
            );
            assert_eq!(server.requests.await.unwrap().len(), 1);
        }
    }

    #[tokio::test]
    async fn maps_401_and_rejects_redirect_without_following_it() {
        for (status, expected) in [
            (401, HttpError::AuthRequired),
            (302, HttpError::RequestFailed),
        ] {
            let server = server(vec![(
                status,
                b"private server detail".to_vec(),
                Duration::ZERO,
            )])
            .await;
            let http = client(server.origin, Duration::from_secs(2));
            let jwt = OfficialJwt::new(JWT.to_owned()).unwrap();
            let error = take_error(http.prepare(&jwt, &link(), "machine-1").await);
            assert_eq!(error, expected);
            assert!(!format!("{error:?} {error}").contains("private server detail"));
            let requests = server.requests.await.unwrap();
            assert_eq!(requests.len(), 1);
            assert!(String::from_utf8_lossy(&requests[0]).contains("GET /api/v1/remote/device "));
        }
    }

    #[tokio::test]
    async fn rejects_not_found_and_server_failure_without_issuing_a_ticket() {
        for status in [404, 500] {
            let server = server(vec![(
                status,
                b"upstream private response".to_vec(),
                Duration::ZERO,
            )])
            .await;
            let http = client(server.origin, Duration::from_secs(2));
            let jwt = OfficialJwt::new(JWT.to_owned()).unwrap();

            let error = take_error(http.prepare(&jwt, &link(), "machine-1").await);
            assert_eq!(error, HttpError::RequestFailed);
            assert!(!format!("{error:?} {error}").contains("upstream private response"));
            assert_eq!(server.requests.await.unwrap().len(), 1);
        }
    }

    #[tokio::test]
    async fn ticket_api_401_is_redacted_and_does_not_return_credentials() {
        let private_body = format!("{JWT} {TICKET} upstream-auth-detail").into_bytes();
        let server = server(vec![
            (200, devices(&matching_device(true)), Duration::ZERO),
            (401, private_body, Duration::ZERO),
        ])
        .await;
        let http = client(server.origin, Duration::from_secs(2));
        let jwt = OfficialJwt::new(JWT.to_owned()).unwrap();

        let error = take_error(http.prepare(&jwt, &link(), "machine-1").await);
        assert_eq!(error, HttpError::AuthRequired);
        let safe_error = format!("{error:?} {error}");
        assert!(!safe_error.contains(JWT));
        assert!(!safe_error.contains(TICKET));
        assert!(!safe_error.contains("upstream-auth-detail"));
        let requests = server.requests.await.unwrap();
        assert_eq!(requests.len(), 2);
        assert!(String::from_utf8_lossy(&requests[1]).starts_with("POST /api/v1/remote/token "));
    }

    #[tokio::test]
    async fn rejects_response_larger_than_one_mib_before_ticket_request() {
        let oversized = vec![b' '; 1024 * 1024 + 1];
        let server = server(vec![(200, oversized, Duration::ZERO)]).await;
        let http = client(server.origin, Duration::from_secs(2));
        let jwt = OfficialJwt::new(JWT.to_owned()).unwrap();

        assert_eq!(
            take_error(http.prepare(&jwt, &link(), "machine-1").await),
            HttpError::ResponseTooLarge
        );
        assert_eq!(server.requests.await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn rejects_invalid_ticket_shape_and_non_positive_expiry_without_leaking_values() {
        for (token, expiry) in [("credential-leak-marker", 60), (TICKET, 0)] {
            let server =
                two_response_server(matching_device(true), ticket_response(token, expiry)).await;
            let http = client(server.origin, Duration::from_secs(2));
            let jwt = OfficialJwt::new(JWT.to_owned()).unwrap();
            let error = take_error(http.prepare(&jwt, &link(), "machine-1").await);

            assert_eq!(error, HttpError::InvalidTicket);
            assert!(!format!("{error:?} {error}").contains(token));
            assert_eq!(server.requests.await.unwrap().len(), 2);
        }
    }

    #[tokio::test]
    async fn bounds_the_complete_prepare_operation_with_a_timeout() {
        let server = server(vec![(
            200,
            devices(&matching_device(true)),
            Duration::from_millis(250),
        )])
        .await;
        let http = client(server.origin, Duration::from_millis(50));
        let jwt = OfficialJwt::new(JWT.to_owned()).unwrap();

        assert_eq!(
            take_error(http.prepare(&jwt, &link(), "machine-1").await),
            HttpError::Timeout
        );
        let requests = server.requests.await.unwrap();
        assert_eq!(requests.len(), 1);
    }

    #[tokio::test]
    async fn rejects_wrong_local_mid_before_requesting_devices_or_ticket() {
        let server = server(Vec::new()).await;
        let http = client(server.origin, Duration::from_secs(2));
        let jwt = OfficialJwt::new(JWT.to_owned()).unwrap();

        assert_eq!(
            take_error(http.prepare(&jwt, &link(), "another-mid").await),
            HttpError::InvalidLink
        );
        assert!(server.requests.await.unwrap().is_empty());
    }

    #[test]
    fn rejects_invalid_jwt_and_timeout_configuration() {
        assert_eq!(
            take_error(OfficialJwt::new(String::new())),
            HttpError::AuthRequired
        );
        assert_eq!(
            take_error(OfficialHttp::new(Duration::ZERO)),
            HttpError::InvalidTimeout
        );
        assert_eq!(
            take_error(OfficialHttp::new(Duration::from_secs(181))),
            HttpError::InvalidTimeout
        );
    }

    fn take_error<T>(result: Result<T, HttpError>) -> HttpError {
        match result {
            Err(error) => error,
            Ok(_) => panic!("expected a redacted HTTP error"),
        }
    }
}
