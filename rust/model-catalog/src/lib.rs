//! Shared HTTP model list reader. Callers resolve credentials and choose the provider.
use bridge_domain::Model;
use reqwest::header::{ACCEPT, AUTHORIZATION, HeaderMap, HeaderName, HeaderValue, USER_AGENT};
use serde_json::Value;
use std::{collections::BTreeMap, time::Duration};

const MAX_RESPONSE_BYTES: usize = 1024 * 1024;
const MAX_MODEL_ID_LENGTH: usize = 200;

pub struct ApiCatalogRequest {
    pub base_url: String,
    pub bearer_token: Option<String>,
    pub headers: Vec<(String, String)>,
    pub query_params: Vec<(String, String)>,
}

pub async fn fetch_models(request: &ApiCatalogRequest) -> Result<Vec<Model>, String> {
    fetch_models_with_timeout(request, Duration::from_secs(12)).await
}

async fn fetch_models_with_timeout(
    request: &ApiCatalogRequest,
    timeout: Duration,
) -> Result<Vec<Model>, String> {
    let mut url = reqwest::Url::parse(&request.base_url)
        .map_err(|_| "当前 API 地址无效，请检查接入配置".to_owned())?;
    let loopback = match url.host_str() {
        Some(host) if host.eq_ignore_ascii_case("localhost") => true,
        Some(host) => {
            host.parse::<std::net::Ipv4Addr>()
                .is_ok_and(|addr| addr == std::net::Ipv4Addr::LOCALHOST)
                || host
                    .strip_prefix('[')
                    .and_then(|value| value.strip_suffix(']'))
                    .and_then(|value| value.parse::<std::net::Ipv6Addr>().ok())
                    .is_some_and(|addr| addr.is_loopback())
        }
        None => false,
    };
    if !(url.scheme() == "https" || (url.scheme() == "http" && loopback))
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err("当前 API 地址无效，请检查接入配置".into());
    }
    let path = url.path().trim_end_matches('/');
    url.set_path(&format!("{path}/models"));
    if !request.query_params.is_empty() {
        let mut query = url.query_pairs_mut();
        for (name, value) in &request.query_params {
            query.append_pair(name, value);
        }
    }

    let mut headers = HeaderMap::new();
    headers.insert(ACCEPT, HeaderValue::from_static("application/json"));
    headers.insert(USER_AGENT, HeaderValue::from_static("Codex-Mobile-Bridge"));
    for (name, value) in &request.headers {
        let name = HeaderName::from_bytes(name.as_bytes())
            .map_err(|_| "API 认证请求头格式无效，请检查接入配置".to_owned())?;
        let mut value = HeaderValue::from_str(value)
            .map_err(|_| "API 认证请求头格式无效，请检查接入配置".to_owned())?;
        value.set_sensitive(true);
        headers.insert(name, value);
    }
    if let Some(token) = request
        .bearer_token
        .as_deref()
        .filter(|value| !value.is_empty())
    {
        let mut value = HeaderValue::from_str(&format!("Bearer {token}"))
            .map_err(|_| "API 认证请求头格式无效，请检查接入配置".to_owned())?;
        value.set_sensitive(true);
        headers.insert(AUTHORIZATION, value);
    }

    let mut builder = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(timeout);
    // Local provider credentials must only reach the configured loopback service.
    if loopback {
        builder = builder.no_proxy();
    }
    let client = builder
        .build()
        .map_err(|_| "无法连接上游，请检查 API 地址、网络和证书后重试".to_owned())?;
    let mut response = client
        .get(url)
        .headers(headers)
        .send()
        .await
        .map_err(|error| {
            if error.is_timeout() {
                "连接上游超时，请检查 API 地址、网络和证书后重试".to_owned()
            } else {
                "无法连接上游，请检查 API 地址、网络和证书后重试".to_owned()
            }
        })?;

    let status = response.status();
    if status.is_redirection() {
        return Err("上游要求跳转，请填写最终 API 地址后重试".into());
    }
    if status == reqwest::StatusCode::UNAUTHORIZED || status == reqwest::StatusCode::FORBIDDEN {
        return Err("上游拒绝访问，请检查 API Key 和模型列表权限".into());
    }
    if !status.is_success() {
        return Err("上游暂不提供模型列表，请检查 API 地址或手动填写模型 ID".into());
    }
    if response
        .content_length()
        .is_some_and(|length| length > MAX_RESPONSE_BYTES as u64)
    {
        return Err("上游模型列表过大，请手动填写模型 ID".into());
    }
    let mut payload = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| "上游未返回兼容的模型列表，请手动填写模型 ID".to_owned())?
    {
        if payload.len().saturating_add(chunk.len()) > MAX_RESPONSE_BYTES {
            return Err("上游模型列表过大，请手动填写模型 ID".into());
        }
        payload.extend_from_slice(&chunk);
    }
    let value: Value = serde_json::from_slice(&payload)
        .map_err(|_| "上游未返回兼容的模型列表，请手动填写模型 ID".to_owned())?;
    let models = parse_models(&value)?;
    if contains_request_secret(&models, request) {
        return Err("上游未返回兼容的模型列表，请手动填写模型 ID".into());
    }
    Ok(models)
}

fn contains_request_secret(models: &[Model], request: &ApiCatalogRequest) -> bool {
    let mut secrets: Vec<&str> = Vec::new();
    if let Some(token) = request.bearer_token.as_deref().filter(|s| !s.is_empty()) {
        secrets.push(token);
    }
    for (name, value) in &request.headers {
        if !value.is_empty()
            && (name.eq_ignore_ascii_case("authorization")
                || name.eq_ignore_ascii_case("x-api-key")
                || name.to_ascii_lowercase().contains("key")
                || name.to_ascii_lowercase().contains("token")
                || name.to_ascii_lowercase().contains("secret"))
        {
            secrets.push(value.as_str());
        }
    }
    models.iter().any(|model| {
        secrets
            .iter()
            .any(|secret| model.id.contains(secret) || model.name.contains(secret))
    })
}

fn parse_models(value: &Value) -> Result<Vec<Model>, String> {
    let (rows, native_format) = match value {
        Value::Array(rows) => (rows.as_slice(), false),
        Value::Object(object) if object.contains_key("data") => (
            object
                .get("data")
                .and_then(Value::as_array)
                .map(Vec::as_slice)
                .ok_or_else(invalid_catalog)?,
            false,
        ),
        Value::Object(object) if object.contains_key("models") => (
            object
                .get("models")
                .and_then(Value::as_array)
                .map(Vec::as_slice)
                .ok_or_else(invalid_catalog)?,
            true,
        ),
        _ => return Err(invalid_catalog()),
    };
    let id_field = if native_format { "slug" } else { "id" };
    let mut result = BTreeMap::new();
    for row in rows {
        if row.get("hidden").and_then(Value::as_bool) == Some(true)
            || row.get("visibility").and_then(Value::as_str) == Some("hide")
            || row.get("lifecycle").and_then(Value::as_str) == Some("retired")
        {
            continue;
        }
        let Some(id) = row.get(id_field).and_then(Value::as_str) else {
            continue;
        };
        if !valid_model_id(id) {
            continue;
        }
        let name = ["displayName", "display_name", "name"]
            .iter()
            .find_map(|field| {
                row.get(*field)
                    .and_then(Value::as_str)
                    .filter(|value| !value.trim().is_empty() && valid_text(value, 512))
            })
            .unwrap_or(id)
            .to_owned();
        let mut efforts = parse_efforts(row);
        efforts.dedup();
        let default_effort = ["defaultReasoningEffort", "default_reasoning_level"]
            .iter()
            .find_map(|field| row.get(*field).and_then(Value::as_str))
            .filter(|effort| efforts.iter().any(|candidate| candidate == effort))
            .map(str::to_owned);
        result.entry(id.to_owned()).or_insert_with(|| Model {
            id: id.to_owned(),
            name,
            description: String::new(),
            efforts,
            default_effort,
            is_default: false,
            fast_tier: None,
            default_service_tier: None,
        });
    }
    if result.is_empty() {
        return Err("上游未返回可用模型，请手动填写模型 ID".into());
    }
    Ok(result.into_values().collect())
}

fn parse_efforts(row: &Value) -> Vec<String> {
    let mut efforts = Vec::new();
    let values = row
        .get("supportedReasoningEfforts")
        .or_else(|| row.get("supported_reasoning_levels"));
    if let Some(values) = values {
        for entry in values.as_array().into_iter().flatten() {
            let effort = entry
                .get("reasoningEffort")
                .or_else(|| entry.get("effort"))
                .and_then(Value::as_str)
                .or_else(|| entry.as_str());
            if let Some(effort) = effort
                && supported_effort(effort)
                && !efforts.iter().any(|value| value == effort)
            {
                efforts.push(effort.to_owned());
            }
        }
    } else if let Some(efforts_object) = row
        .get("capabilities")
        .and_then(|capabilities| capabilities.get("effort"))
        .filter(|efforts| efforts.get("supported").and_then(Value::as_bool) == Some(true))
    {
        for effort in ["low", "medium", "high", "xhigh", "max"] {
            if efforts_object
                .get(effort)
                .and_then(|value| value.get("supported"))
                .and_then(Value::as_bool)
                == Some(true)
            {
                efforts.push(effort.to_owned());
            }
        }
    }
    efforts
}

fn supported_effort(value: &str) -> bool {
    matches!(
        value,
        "none" | "minimal" | "low" | "medium" | "high" | "xhigh" | "max" | "ultra"
    )
}

fn valid_text(value: &str, limit: usize) -> bool {
    value.chars().count() <= limit && !value.chars().any(char::is_control)
}

fn invalid_catalog() -> String {
    "上游未返回兼容的模型列表，请手动填写模型 ID".into()
}

pub fn valid_model_id(id: &str) -> bool {
    let length = id.chars().count();
    (1..=MAX_MODEL_ID_LENGTH).contains(&length)
        && id.trim() == id
        && !id
            .chars()
            .any(|value| value.is_whitespace() || value.is_control() || is_format_char(value))
}

fn is_format_char(value: char) -> bool {
    matches!(
        value as u32,
        0x00ad
            | 0x061c
            | 0x06dd
            | 0x070f
            | 0x08e2
            | 0x180e
            | 0x200b..=0x200f
            | 0x202a..=0x202e
            | 0x2060..=0x2064
            | 0x2066..=0x206f
            | 0xfeff
            | 0xfff9..=0xfffb
            | 0x110bd
            | 0x110cd
            | 0x1bca0..=0x1bca3
            | 0x1d173..=0x1d17a
            | 0xe0001
            | 0xe0020..=0xe007f
    ) || matches!(value as u32, 0x0600..=0x0605 | 0x0890..=0x0891 | 0x13430..=0x1343f)
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Result;
    use serde_json::json;
    use std::sync::{Arc, Mutex};
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };

    async fn serve_once(response: Vec<u8>) -> Result<(String, Arc<Mutex<String>>)> {
        let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).await?;
        let address = listener.local_addr()?;
        let received = Arc::new(Mutex::new(String::new()));
        let saved = received.clone();
        tokio::spawn(async move {
            let Ok((mut stream, _)) = listener.accept().await else {
                return;
            };
            let mut request = Vec::new();
            let mut buffer = [0; 1024];
            loop {
                let Ok(count) = stream.read(&mut buffer).await else {
                    return;
                };
                if count == 0 {
                    break;
                }
                request.extend_from_slice(&buffer[..count]);
                if request.windows(4).any(|window| window == b"\r\n\r\n") {
                    break;
                }
            }
            *saved.lock().unwrap() = String::from_utf8_lossy(&request).to_string();
            let _ = stream.write_all(&response).await;
            let _ = stream.shutdown().await;
        });
        Ok((format!("http://{address}/v1"), received))
    }

    fn response(status: &str, body: &[u8], extra: &str) -> Vec<u8> {
        let mut value = format!(
            "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n{extra}\r\n",
            body.len()
        )
        .into_bytes();
        value.extend_from_slice(body);
        value
    }

    fn request(base_url: String) -> ApiCatalogRequest {
        ApiCatalogRequest {
            base_url,
            bearer_token: Some("test-secret".into()),
            headers: vec![("x-profile".into(), "fixture".into())],
            query_params: vec![("route".into(), "cc-switch/model".into())],
        }
    }

    #[test]
    fn parses_openai_and_native_cc_switch_formats_without_exposing_unknown_fields() -> Result<()> {
        let openai = parse_models(&json!({"data":[
            {"id":"route/模型","display_name":"模型显示名","supported_reasoning_levels":["high",{"effort":"xhigh"}],"default_reasoning_level":"high","apiKey":"never-return-this"},
            {"id":"hidden","hidden":true},
            {"id":"retired","lifecycle":"retired"},
            {"id":"invalid model"}
        ]})).map_err(anyhow::Error::msg)?;
        assert_eq!(openai.len(), 1);
        assert_eq!(openai[0].id, "route/模型");
        assert_eq!(openai[0].name, "模型显示名");
        assert_eq!(openai[0].efforts, ["high", "xhigh"]);
        assert_eq!(openai[0].default_effort.as_deref(), Some("high"));
        assert!(!serde_json::to_string(&openai)?.contains("never-return-this"));

        let cc_switch = parse_models(&json!({"models":[
            {"slug":"group/route","visibility":"list","capabilities":{"effort":{"supported":true,"low":{"supported":true},"high":{"supported":true}}}},
            {"slug":"hidden","visibility":"hide"},
            {"slug":"group/route"}
        ]})).map_err(anyhow::Error::msg)?;
        assert_eq!(cc_switch.len(), 1);
        assert_eq!(cc_switch[0].id, "group/route");
        assert_eq!(cc_switch[0].efforts, ["low", "high"]);
        Ok(())
    }

    #[test]
    fn loopback_catalog_ignores_ambient_proxies() -> Result<()> {
        // Keep process-wide proxy settings out of concurrent tests.
        let output = std::process::Command::new(std::env::current_exe()?)
            .args([
                "--exact",
                "tests::sends_only_the_configured_catalog_request_and_never_follows_redirects",
            ])
            .env("HTTP_PROXY", "http://127.0.0.1:1")
            .env("http_proxy", "http://127.0.0.1:1")
            .env("NO_PROXY", "localhost")
            .env("no_proxy", "localhost")
            .output()?;
        let report = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && report.contains("1 passed"),
            "{report}"
        );
        Ok(())
    }

    #[tokio::test]
    async fn sends_only_the_configured_catalog_request_and_never_follows_redirects() -> Result<()> {
        let body = br#"{"data":[{"id":"route/model"}]}"#;
        let (base_url, received) = serve_once(response(
            "200 OK",
            body,
            "Content-Type: application/json\r\n",
        ))
        .await?;
        let catalog = fetch_models(&request(base_url))
            .await
            .map_err(anyhow::Error::msg)?;
        assert_eq!(catalog[0].id, "route/model");
        let received_request = received.lock().unwrap().to_ascii_lowercase();
        assert!(received_request.starts_with("get /v1/models?route=cc-switch%2fmodel http/1.1"));
        assert!(received_request.contains("authorization: bearer test-secret"));
        assert!(received_request.contains("x-profile: fixture"));

        let (base_url, redirected) =
            serve_once(response("302 Found", b"", "Location: /next\r\n")).await?;
        let error = fetch_models(&request(base_url)).await.unwrap_err();
        assert!(error.contains("要求跳转"));
        assert!(redirected.lock().unwrap().contains("GET /v1/models"));
        Ok(())
    }

    #[tokio::test]
    async fn rejects_oversized_and_timed_out_responses_without_returning_request_secrets()
    -> Result<()> {
        let (base_url, _) =
            serve_once(response("200 OK", &vec![b'x'; MAX_RESPONSE_BYTES + 1], "")).await?;
        let error = fetch_models(&request(base_url)).await.unwrap_err();
        assert!(error.contains("过大"));
        assert!(!error.contains("test-secret"));

        let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).await?;
        let address = listener.local_addr()?;
        tokio::spawn(async move {
            if let Ok((mut stream, _)) = listener.accept().await {
                let mut request = [0; 1024];
                let _ = stream.read(&mut request).await;
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        });
        let error = fetch_models_with_timeout(
            &request(format!("http://{address}/v1")),
            Duration::from_millis(20),
        )
        .await
        .unwrap_err();
        assert!(error.contains("超时"));
        assert!(!error.contains("test-secret"));
        Ok(())
    }

    #[tokio::test]
    async fn rejects_remote_http_and_redacts_upstream_secret_echoes() -> Result<()> {
        let remote_http = ApiCatalogRequest {
            base_url: "http://api.example.test/v1".into(),
            bearer_token: Some("synthetic-bearer-secret".into()),
            headers: vec![("x-api-key".into(), "synthetic-header-secret".into())],
            query_params: Vec::new(),
        };
        let error = fetch_models(&remote_http).await.unwrap_err();
        assert_eq!(error, "当前 API 地址无效，请检查接入配置");
        assert!(!error.contains("synthetic-"));

        let echoed_401 =
            br#"{"error":"invalid token synthetic-bearer-secret / synthetic-header-secret"}"#;
        let (base_url, _) = serve_once(response(
            "401 Unauthorized",
            echoed_401,
            "Content-Type: application/json\r\n",
        ))
        .await?;
        let mut req = request(base_url);
        req.bearer_token = Some("synthetic-bearer-secret".into());
        req.headers
            .push(("x-api-key".into(), "synthetic-header-secret".into()));
        let error = fetch_models(&req).await.unwrap_err();
        assert_eq!(error, "上游拒绝访问，请检查 API Key 和模型列表权限");
        assert!(!error.contains("synthetic-"));

        let echoed_model =
            br#"{"data":[{"id":"route/ok","displayName":"leak-synthetic-header-secret"}]}"#;
        let (base_url, _) = serve_once(response(
            "200 OK",
            echoed_model,
            "Content-Type: application/json\r\n",
        ))
        .await?;
        req.base_url = base_url;
        let error = fetch_models(&req).await.unwrap_err();
        assert_eq!(error, "上游未返回兼容的模型列表，请手动填写模型 ID");
        assert!(!error.contains("synthetic-"));
        Ok(())
    }
}
