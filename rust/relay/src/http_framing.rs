//! Cloud HTTP framing; the gateway owns API authorization and capabilities.

use crate::protocol::{MAX_BODY, download_headers, is_valid_etag, split_url};
use crate::stream::{RelayError, RelayResult};
use std::collections::BTreeMap;

pub const MAX_PATH_LENGTH: usize = 8192;
pub const MAX_METHOD_LENGTH: usize = 32;

fn is_http_method_token_char(byte: u8) -> bool {
    byte.is_ascii_alphanumeric()
        || matches!(
            byte,
            b'!' | b'#'
                | b'$'
                | b'%'
                | b'&'
                | b'\''
                | b'*'
                | b'+'
                | b'.'
                | b'^'
                | b'_'
                | b'`'
                | b'|'
                | b'~'
                | b'-'
        )
}

pub fn validate_relative_path(value: &str) -> RelayResult<()> {
    let parsed = split_url(value);
    if parsed.has_scheme || parsed.has_netloc || value.contains('#') {
        return Err(RelayError::value("Origin-relative HTTP path required"));
    }
    if parsed.path.contains('%') || value.contains('\\') {
        return Err(RelayError::value("Origin-relative HTTP path required"));
    }
    if !value.starts_with('/') || parsed.path.contains("//") {
        return Err(RelayError::value("Origin-relative HTTP path required"));
    }
    if parsed
        .path
        .split('/')
        .any(|part| matches!(part, "." | ".."))
    {
        return Err(RelayError::value("Origin-relative HTTP path required"));
    }
    Ok(())
}

pub fn validate_path(value: &str) -> RelayResult<()> {
    if value.len() > MAX_PATH_LENGTH {
        return Err(RelayError::value("Invalid request path"));
    }
    if value.chars().any(|ch| (ch as u32) < 32 || ch == '\x7f') {
        return Err(RelayError::value("Invalid request path"));
    }
    validate_relative_path(value)
}

pub fn validate_http_request(method: &str, path: &str, size: usize) -> RelayResult<()> {
    validate_path(path)?;
    if method.is_empty()
        || method.len() > MAX_METHOD_LENGTH
        || !method.bytes().all(is_http_method_token_char)
    {
        return Err(RelayError::value("Invalid HTTP method"));
    }
    if size > MAX_BODY {
        return Err(RelayError::value("Invalid body size"));
    }
    if matches!(method, "GET" | "HEAD") && size != 0 {
        return Err(RelayError::value("Read request body is not allowed"));
    }
    Ok(())
}

pub fn request_headers(
    method: &str,
    value: &BTreeMap<String, String>,
) -> RelayResult<BTreeMap<String, String>> {
    let headers = download_headers(value, false)?;
    if headers.is_empty() {
        return Ok(headers);
    }
    let Some(range) = headers.get("Range") else {
        return Err(RelayError::value("Range negotiation requires a GET range"));
    };
    if method != "GET" {
        return Err(RelayError::value("Range negotiation requires a GET range"));
    }
    let Some(spec) = range.strip_prefix("bytes=") else {
        return Err(RelayError::value(
            "Only one bounded byte range is supported",
        ));
    };
    let Some((start_str, end_str)) = spec.split_once('-') else {
        return Err(RelayError::value(
            "Only one bounded byte range is supported",
        ));
    };
    if !(1..=18).contains(&start_str.len())
        || !(1..=18).contains(&end_str.len())
        || !start_str.bytes().all(|b| b.is_ascii_digit())
        || !end_str.bytes().all(|b| b.is_ascii_digit())
    {
        return Err(RelayError::value(
            "Only one bounded byte range is supported",
        ));
    }
    let start: u128 = start_str
        .parse()
        .map_err(|_| RelayError::value("Only one bounded byte range is supported"))?;
    let end: u128 = end_str
        .parse()
        .map_err(|_| RelayError::value("Only one bounded byte range is supported"))?;
    if end < start || end - start + 1 > MAX_BODY as u128 {
        return Err(RelayError::value("Download range exceeds channel limit"));
    }
    if let Some(if_range) = headers.get("If-Range")
        && !is_valid_etag(if_range, false)
    {
        return Err(RelayError::value(
            "A strong entity tag is required for resuming",
        ));
    }
    Ok(headers)
}
