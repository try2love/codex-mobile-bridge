use super::{INVALID, Login};
use anyhow::{Context, Result, ensure};
use axum::{
    extract::Request,
    http::{HeaderMap, HeaderName, HeaderValue, Method, header, request::Parts},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use percent_encoding::percent_decode_str;
use regex::Regex;
use std::{
    sync::LazyLock,
    time::{Duration, Instant},
};

#[cfg(test)]
mod tests;

pub(super) fn login(headers: &HeaderMap) -> Result<Login> {
    ensure!(
        headers.get_all(header::LOCATION).iter().count() == 1
            && matches!(headers[header::LOCATION].to_str()?, "/" | "./")
    );
    let mut values = headers.get_all(header::SET_COOKIE).iter();
    let raw = values.next().context(INVALID)?.to_str()?;
    ensure!(raw.len() <= 4096 && values.next().is_none());
    let cookie = cookie::Cookie::parse(raw)?;
    ensure!(
        cookie.name().starts_with("dsh-auth-")
            && !cookie.value().is_empty()
            && cookie.path() == Some("/")
            && cookie.domain().is_none()
            && cookie.http_only() == Some(true)
    );
    let seconds = cookie
        .max_age()
        .map_or(3600, |age| age.whole_seconds())
        .min(86400);
    ensure!(seconds > 60);
    let mut value = HeaderValue::from_str(&format!("{}={}", cookie.name(), cookie.value()))?;
    value.set_sensitive(true);
    Ok(Login {
        cookie: value,
        expires: Instant::now() + Duration::from_secs(seconds as u64 - 60),
    })
}

fn safe_path(path: &str) -> Result<()> {
    let decoded = percent_decode_str(path).decode_utf8()?;
    ensure!(
        !decoded.starts_with("//")
            && !decoded.contains(['\\', '%'])
            && !decoded.contains(char::is_control)
            && !decoded.split('/').any(|p| matches!(p, "." | ".."))
    );
    Ok(())
}

pub(super) fn target(request: &Request) -> Result<String> {
    let uri = request.uri();
    let path = uri.path().strip_prefix("/harness").context(INVALID)?;
    ensure!(path.starts_with('/') && uri.authority().is_none() && uri.scheme().is_none());
    safe_path(path)?;
    if let Some(query) = uri.query() {
        ensure!(!url::form_urlencoded::parse(query.as_bytes()).any(|(key, _)| key == "token"));
    }
    let headers = request.headers();
    ensure!(
        !headers.contains_key(header::TRANSFER_ENCODING)
            && headers.get_all(header::CONTENT_LENGTH).iter().count() <= 1
    );
    let length = if let Some(value) = headers.get(header::CONTENT_LENGTH) {
        ensure!(value.as_bytes().iter().all(u8::is_ascii_digit));
        value.to_str()?.parse::<u64>()?
    } else {
        0
    };
    ensure!(length <= 300 * 1024 * 1024);
    match *request.method() {
        Method::GET | Method::HEAD => ensure!(length == 0),
        Method::POST | Method::PUT | Method::PATCH | Method::DELETE => {}
        _ => anyhow::bail!(INVALID),
    }
    if headers.contains_key(header::UPGRADE) {
        ensure!(
            *request.method() == Method::GET
                && path == "/api/remote.mux"
                && connection_upgrade(headers)
        );
        ensure!(
            headers.get_all(header::SEC_WEBSOCKET_KEY).iter().count() == 1
                && headers
                    .get(header::UPGRADE)
                    .is_some_and(|v| v.as_bytes().eq_ignore_ascii_case(b"websocket"))
                && headers
                    .get(header::SEC_WEBSOCKET_VERSION)
                    .is_some_and(|v| v == "13")
                && STANDARD
                    .decode(headers[header::SEC_WEBSOCKET_KEY].as_bytes())?
                    .len()
                    == 16
        );
    }
    Ok(uri
        .path_and_query()
        .context(INVALID)?
        .as_str()
        .strip_prefix("/harness")
        .context(INVALID)?
        .to_owned())
}

fn connection_names(headers: &HeaderMap, name: &str) -> bool {
    headers
        .get_all(header::CONNECTION)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .any(|value| {
            value
                .split(',')
                .any(|part| part.trim().eq_ignore_ascii_case(name))
        })
}

pub(super) fn connection_upgrade(headers: &HeaderMap) -> bool {
    connection_names(headers, "upgrade")
}

fn copy(source: &HeaderMap, target: &mut HeaderMap, names: &[HeaderName]) {
    for name in names {
        if !connection_names(source, name.as_str()) {
            for value in source.get_all(name) {
                target.append(name, value.clone());
            }
        }
    }
}

pub(super) fn upstream(parts: &Parts, target: String, port: u16) -> Result<hyper::Request<()>> {
    let mut result = hyper::Request::builder()
        .method(parts.method.clone())
        .uri(target)
        .header(header::HOST, format!("127.0.0.1:{port}"))
        .header(header::ORIGIN, format!("http://127.0.0.1:{port}"))
        .header("sec-fetch-site", "same-origin")
        .body(())?;
    let headers = result.headers_mut();
    let source = &parts.headers;
    if source.contains_key(header::UPGRADE) {
        headers.insert(header::UPGRADE, HeaderValue::from_static("websocket"));
        headers.insert(header::CONNECTION, HeaderValue::from_static("Upgrade"));
        headers.insert(
            header::SEC_WEBSOCKET_KEY,
            source[header::SEC_WEBSOCKET_KEY].clone(),
        );
        headers.insert(
            header::SEC_WEBSOCKET_VERSION,
            HeaderValue::from_static("13"),
        );
        copy(source, headers, &[header::SEC_WEBSOCKET_PROTOCOL]);
    } else {
        headers.insert(header::CONNECTION, HeaderValue::from_static("close"));
        headers.insert(
            header::ACCEPT_ENCODING,
            HeaderValue::from_static("identity"),
        );
        if let Some(size) = source.get(header::CONTENT_LENGTH) {
            headers.insert(header::CONTENT_LENGTH, size.clone());
        }
        copy(
            source,
            headers,
            &[
                header::ACCEPT,
                header::ACCEPT_LANGUAGE,
                header::CONTENT_TYPE,
                header::CONTENT_RANGE,
                header::CONTENT_DISPOSITION,
                header::IF_NONE_MATCH,
                header::IF_MODIFIED_SINCE,
                header::IF_RANGE,
                header::RANGE,
                header::USER_AGENT,
            ],
        );
    }
    Ok(result)
}

fn location(value: &str, port: u16) -> Result<HeaderValue> {
    let prefix = format!("http://127.0.0.1:{port}/");
    let value = if value.starts_with(&prefix) {
        &value[prefix.len() - 1..]
    } else {
        value
    };
    ensure!(value.trim() == value && !value.contains('\\'));
    let path = value.split(['?', '#']).next().context(INVALID)?;
    ensure!(!path.split('/').next().context(INVALID)?.contains(':'));
    safe_path(path)?;
    if value.starts_with('/') {
        Ok(format!("/harness{value}").parse()?)
    } else {
        Ok(value.parse()?)
    }
}

pub(super) fn outgoing(source: &HeaderMap, port: u16, head: bool) -> Result<HeaderMap> {
    let mut headers = HeaderMap::new();
    copy(
        source,
        &mut headers,
        &[
            header::CONTENT_TYPE,
            header::CONTENT_ENCODING,
            header::CONTENT_DISPOSITION,
            header::CONTENT_RANGE,
            header::ACCEPT_RANGES,
            header::CONTENT_LANGUAGE,
            header::ETAG,
            header::LAST_MODIFIED,
            header::CONTENT_SECURITY_POLICY,
        ],
    );
    if head {
        copy(source, &mut headers, &[header::CONTENT_LENGTH]);
    }
    if let Some(value) = source.get(header::LOCATION) {
        ensure!(source.get_all(header::LOCATION).iter().count() == 1);
        headers.insert(header::LOCATION, location(value.to_str()?, port)?);
    }
    Ok(headers)
}

pub(super) fn index(page: &str, origin: &str) -> Result<(String, HeaderValue)> {
    // Browsers fetch the manifest without cookies unless the link opts in.
    static MANIFEST: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?i)<link\b[^>]*\brel\s*=\s*["']manifest["'][^>]*>"#).unwrap()
    });
    static CREDENTIALS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?i)\s+crossorigin(?:\s*=\s*(?:"[^"]*"|'[^']*'|[^\s>]+))?"#).unwrap()
    });
    let page = MANIFEST.replace_all(page, |tag: &regex::Captures| {
        let link = CREDENTIALS.replace_all(&tag[0], "");
        format!(
            r#"{} crossorigin="use-credentials">"#,
            link.trim_end_matches('>').trim_end_matches('/')
        )
    });
    // DSH constructs a Function when loading its plugin descriptors. Confine
    // that capability to the official index and its own mounted resources.
    // The origin is the gateway's configured listener, never a request header.
    use sha2::{Digest, Sha256};
    static INLINE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?is)<script>(.*?)</script>").unwrap());
    let mount = format!("{origin}/harness/");
    let authority = origin.strip_prefix("http://").context(INVALID)?;
    let mut scripts = format!("{mount} 'unsafe-eval'");
    for tag in INLINE.captures_iter(&page) {
        let source = tag[1].replace("\r\n", "\n").replace('\r', "\n");
        let digest = STANDARD.encode(Sha256::digest(source.as_bytes()));
        scripts.push_str(&format!(" 'sha256-{digest}'"));
        ensure!(scripts.len() <= 8192);
    }
    let policy = format!(
        "default-src {mount}; script-src {scripts}; style-src {mount} 'unsafe-inline'; img-src {mount} blob: data:; font-src {mount} data:; connect-src {mount} ws://{authority}/harness/api/remote.mux; worker-src {mount} blob:; frame-src 'none'; frame-ancestors 'none'; base-uri {mount}; form-action {mount}; object-src 'none'"
    );
    Ok((page.into_owned(), HeaderValue::from_str(&policy)?))
}
