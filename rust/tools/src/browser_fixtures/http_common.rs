//! Shared HTTP/1.1, gzip, and update-subscription helpers for browser fixtures.
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Map, Value, json};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
};
use url::form_urlencoded;

pub fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("bridge-tools lives under <repo>/rust/tools")
        .components()
        .collect()
}

pub const UPDATE_TOPICS: &[&str] = &[
    "activity",
    "agents",
    "clients",
    "display-preferences",
    "list",
    "notifications",
    "queue",
    "quota-continuation",
    "session",
    "terminal",
];

#[derive(Clone, Debug)]
pub struct HttpRequest {
    pub method: String,
    pub target: String,
    pub path: String,
    pub raw_query: Option<String>,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl HttpRequest {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    pub fn query_first(&self, key: &str) -> Option<String> {
        self.raw_query.as_ref().and_then(|q| {
            form_urlencoded::parse(q.as_bytes())
                .find(|(k, _)| k == key)
                .map(|(_, v)| v.into_owned())
        })
    }

    pub fn connection_close(&self) -> bool {
        self.header("Connection")
            .is_some_and(|v| v.split(',').any(|p| p.trim().eq_ignore_ascii_case("close")))
    }
}

pub async fn read_http_request<R: AsyncBufReadExt + Unpin>(
    reader: &mut R,
) -> Result<Option<HttpRequest>> {
    let mut line = Vec::new();
    let mut limited = reader.take(65537);
    let n = limited.read_until(b'\n', &mut line).await?;
    if n == 0 {
        return Ok(None);
    }
    ensure!(n <= 65536, "HTTP request line too large");
    let req_line = String::from_utf8_lossy(&line);
    let req_line = req_line.trim_end_matches(['\r', '\n']);
    if req_line.is_empty() {
        return Ok(None);
    }
    let mut parts = req_line.split_whitespace();
    let method = parts.next().context("missing HTTP method")?.to_owned();
    let target = parts.next().context("missing HTTP target")?.to_owned();

    let mut headers = Vec::new();
    let mut total_header_bytes = n;
    loop {
        let mut hline = Vec::new();
        let count = limited.read_until(b'\n', &mut hline).await?;
        if count == 0 {
            return Ok(None);
        }
        total_header_bytes += count;
        ensure!(total_header_bytes <= 65536, "HTTP headers too large");
        let text = String::from_utf8_lossy(&hline);
        let trimmed = text.trim_end_matches(['\r', '\n']);
        if trimmed.is_empty() {
            break;
        }
        if let Some((name, val)) = trimmed.split_once(':') {
            headers.push((name.trim().to_owned(), val.trim().to_owned()));
        }
    }

    let mut content_len = None;
    for (key, value) in &headers {
        ensure!(
            !key.eq_ignore_ascii_case("Transfer-Encoding"),
            "Unsupported framing"
        );
        if key.eq_ignore_ascii_case("Content-Length") {
            ensure!(content_len.is_none(), "Multiple content lengths");
            content_len = Some(value.parse::<usize>()?);
        }
    }
    let content_len = content_len.unwrap_or_default();
    ensure!(content_len <= 60000, "HTTP body too large");
    let mut body = vec![0u8; content_len];
    if content_len > 0 {
        reader.read_exact(&mut body).await?;
    }

    let without_frag = target.split('#').next().unwrap_or(&target);
    let (path, raw_query) = match without_frag.split_once('?') {
        Some((p, q)) => (p.to_owned(), Some(q.to_owned())),
        None => (without_frag.to_owned(), None),
    };

    Ok(Some(HttpRequest {
        method,
        target,
        path,
        raw_query,
        headers,
        body,
    }))
}

pub fn status_reason(status: u16) -> &'static str {
    match status {
        101 => "Switching Protocols",
        200 => "OK",
        202 => "Accepted",
        204 => "No Content",
        206 => "Partial Content",
        302 => "Found",
        304 => "Not Modified",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        409 => "Conflict",
        413 => "Payload Too Large",
        416 => "Requested Range Not Satisfiable",
        429 => "Too Many Requests",
        500 => "Internal Server Error",
        503 => "Service Unavailable",
        _ => "Response",
    }
}

pub async fn write_http_response(
    stream: &mut TcpStream,
    status: u16,
    headers: &[(String, String)],
    body: &[u8],
    close: bool,
) -> std::io::Result<()> {
    let mut head = format!("HTTP/1.1 {status} {}\r\n", status_reason(status));
    let mut has_len = false;
    let mut has_conn = false;
    for (k, v) in headers {
        if k.eq_ignore_ascii_case("Content-Length") {
            has_len = true;
        }
        if k.eq_ignore_ascii_case("Connection") {
            has_conn = true;
        }
        head.push_str(k);
        head.push_str(": ");
        head.push_str(v);
        head.push_str("\r\n");
    }
    if !has_len && status != 304 && status != 101 {
        head.push_str(&format!("Content-Length: {}\r\n", body.len()));
    }
    if !has_conn {
        head.push_str(if close {
            "Connection: close\r\n"
        } else {
            "Connection: keep-alive\r\n"
        });
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes()).await?;
    if status != 304 && status != 101 && !body.is_empty() {
        stream.write_all(body).await?;
    }
    stream.flush().await
}

pub fn gzip_encode(data: &[u8]) -> Vec<u8> {
    use flate2::{Compression, write::GzEncoder};
    use std::io::Write;
    let mut encoder = GzEncoder::new(Vec::new(), Compression::fast());
    encoder.write_all(data).expect("writing gzip to a Vec");
    encoder.finish().expect("finishing gzip in a Vec")
}

fn valid_printable_str(val: Option<&Value>, limit: usize) -> Option<&str> {
    let s = val?.as_str()?;
    if !s.is_empty() && s.chars().count() <= limit && s.chars().all(|c| (c as u32) >= 32) {
        Some(s)
    } else {
        None
    }
}

fn valid_uuid_36(s: &str) -> bool {
    s.len() == 36
        && s.bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase() || b == b'-')
}

/// Exact port of `bridge.api.updates.parse_specs`.
pub fn parse_update_specs(body: &Value) -> Result<Vec<Value>> {
    let obj = body
        .as_object()
        .ok_or_else(|| anyhow::anyhow!("Invalid update subscription count"))?;
    if obj.len() != 1 || !obj.contains_key("specs") {
        bail!("Invalid update subscription count");
    }
    let values = obj
        .get("specs")
        .and_then(Value::as_array)
        .ok_or_else(|| anyhow::anyhow!("Invalid update subscription count"))?;
    if !(1..=16).contains(&values.len()) {
        bail!("Invalid update subscription count");
    }
    let mut out = Vec::with_capacity(values.len());
    for raw_spec in values {
        let spec_obj = raw_spec
            .as_object()
            .ok_or_else(|| anyhow::anyhow!("Invalid update subscription"))?;
        let kind = spec_obj
            .get("kind")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow::anyhow!("Invalid update subscription"))?;
        let expected_keys: &[&str] = match kind {
            "clients" | "notifications" | "quota-continuation" | "display-preferences" => &["kind"],
            "activity" => &["kind", "hosts"],
            "list" => &["kind", "provider", "entry"],
            "session" | "queue" | "agents" => &["kind", "provider", "entry", "host", "id"],
            "terminal" => &[
                "kind", "provider", "entry", "host", "id", "terminal", "mode",
            ],
            _ => bail!("Invalid update subscription"),
        };
        if spec_obj.len() != expected_keys.len()
            || !expected_keys.iter().all(|k| spec_obj.contains_key(*k))
        {
            bail!("Invalid update subscription");
        }
        if matches!(
            kind,
            "clients" | "notifications" | "quota-continuation" | "display-preferences"
        ) {
            out.push(raw_spec.clone());
            continue;
        }
        if kind == "activity" {
            let groups = spec_obj
                .get("hosts")
                .and_then(Value::as_object)
                .ok_or_else(|| anyhow::anyhow!("Invalid update activity scope"))?;
            if !(1..=20).contains(&groups.len()) {
                bail!("Invalid update activity scope");
            }
            let mut normalized_hosts = Map::new();
            let mut sorted_keys: Vec<&String> = groups.keys().collect();
            sorted_keys.sort();
            for host in sorted_keys {
                if host.is_empty()
                    || host.chars().count() > 256
                    || !host.chars().all(|c| (c as u32) >= 32)
                {
                    bail!("Invalid update activity scope");
                }
                let ids = groups[host]
                    .as_array()
                    .ok_or_else(|| anyhow::anyhow!("Invalid update activity scope"))?;
                if ids.len() > 500 {
                    bail!("Invalid update activity scope");
                }
                let mut dedup = BTreeSet::new();
                for id_val in ids {
                    let sid = id_val
                        .as_str()
                        .ok_or_else(|| anyhow::anyhow!("Invalid update activity scope"))?;
                    if !valid_uuid_36(sid) {
                        bail!("Invalid update activity scope");
                    }
                    dedup.insert(sid.to_owned());
                }
                normalized_hosts.insert(
                    host.clone(),
                    Value::Array(dedup.into_iter().map(Value::String).collect()),
                );
            }
            out.push(json!({"kind": "activity", "hosts": normalized_hosts}));
            continue;
        }

        let provider = spec_obj
            .get("provider")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow::anyhow!("Invalid update provider"))?;
        if !matches!(
            provider,
            "codex" | "claude" | "deepseek" | "zcode" | "antigravity"
        ) {
            bail!("Invalid update provider");
        }
        let entry = spec_obj
            .get("entry")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow::anyhow!("Invalid update provider"))?;
        if provider == "codex" {
            if !entry.is_empty()
                && !(entry.chars().count() <= 256
                    && entry.chars().all(|c| (c as u32) >= 32)
                    && (entry == "desktop"
                        || entry.starts_with("codex:")
                        || entry.starts_with("wsl:")))
            {
                bail!("Invalid Codex entry");
            }
        } else if !entry.is_empty() {
            let valid_instance = matches!(provider, "claude" | "deepseek")
                && entry
                    .strip_prefix(&format!("{provider}:"))
                    .is_some_and(|hex_part| {
                        hex_part.len() == 32
                            && hex_part
                                .bytes()
                                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
                    });
            if !valid_instance {
                bail!("Invalid desktop entry");
            }
        }

        if kind == "list" {
            out.push(raw_spec.clone());
            continue;
        }

        let host = valid_printable_str(spec_obj.get("host"), 256)
            .ok_or_else(|| anyhow::anyhow!("Invalid update session scope"))?;
        let sid = valid_printable_str(spec_obj.get("id"), 512)
            .ok_or_else(|| anyhow::anyhow!("Invalid update session scope"))?;
        if (provider == "codex" && (!valid_uuid_36(sid) || (!entry.is_empty() && entry != host)))
            || (provider != "codex" && host != "local")
            || (kind == "queue" && provider != "codex")
            || (kind == "agents" && !matches!(provider, "codex" | "antigravity"))
        {
            bail!("Invalid update session scope");
        }
        if kind == "terminal" {
            let mode = spec_obj.get("mode").and_then(Value::as_str).unwrap_or("");
            let terminal = spec_obj
                .get("terminal")
                .and_then(Value::as_str)
                .unwrap_or("");
            if !matches!(mode, "pty" | "command") || !valid_uuid_36(terminal) {
                bail!("Invalid update terminal scope");
            }
        }
        out.push(raw_spec.clone());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gzip_roundtrips_with_header_crc_and_size() {
        let payload = b"hello browser fixture gzip payload ".repeat(100);
        let compressed = gzip_encode(&payload);
        assert_eq!(&compressed[..3], &[0x1f, 0x8b, 0x08]);
        let trailer_len =
            u32::from_le_bytes(compressed[compressed.len() - 4..].try_into().unwrap());
        assert_eq!(trailer_len as usize, payload.len());
        let mut unpacked = Vec::new();
        std::io::Read::read_to_end(
            &mut flate2::read::GzDecoder::new(compressed.as_slice()),
            &mut unpacked,
        )
        .unwrap();
        assert_eq!(unpacked, payload);
    }

    #[test]
    fn parse_update_specs_enforces_gateway_rules() {
        let ok = json!({
            "specs": [
                {"kind": "clients"},
                {"kind": "display-preferences"},
                {"kind": "session", "provider": "codex", "entry": "", "host": "local", "id": "12345678-1234-4234-9234-123456789012"},
                {"kind": "session", "provider": "claude", "entry": "", "host": "local", "id": "12345678-1234-4234-9234-123456789012"}
            ]
        });
        assert_eq!(parse_update_specs(&ok).unwrap().len(), 4);
        assert!(parse_update_specs(&json!({"specs": []})).is_err());
        assert!(parse_update_specs(&json!({"specs": [{"kind": "unknown"}]})).is_err());
        assert!(parse_update_specs(&json!({"specs": [{"kind": "clients"}], "extra": 1})).is_err());
    }
}
