use axum::{
    http::{HeaderMap, HeaderValue, StatusCode, Uri, header},
    response::{IntoResponse, Response},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use futures_util::stream;
#[cfg(test)]
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::LazyLock,
};

pub const VERSION_KEY: &str = "v";

pub const HTML_PREVIEW_SHELL_PATH: &str = "/html-preview-shell";
pub const HTML_PREVIEW_SHELL_CSP: &str = concat!(
    "sandbox allow-scripts; default-src 'none'; script-src 'unsafe-inline'; ",
    "style-src 'unsafe-inline'; img-src data:; font-src data:; media-src data:; ",
    "connect-src 'none'; frame-src 'none'; object-src 'none'; worker-src 'none'; ",
    "base-uri 'none'; form-action 'none'; frame-ancestors 'self'"
);

pub const VISUALIZE_SHELL_PATH: &str = "/visualize-shell";
pub const VISUALIZE_SHELL_CSP: &str = concat!(
    "sandbox allow-scripts; default-src 'none'; script-src 'unsafe-inline' ",
    "https://cdnjs.cloudflare.com https://esm.sh https://cdn.jsdelivr.net https://unpkg.com ",
    "https://persistent.oaistatic.com/plugins/visualize/; ",
    "style-src 'unsafe-inline' https://cdnjs.cloudflare.com https://esm.sh https://cdn.jsdelivr.net ",
    "https://unpkg.com https://persistent.oaistatic.com/plugins/visualize/ ",
    "https://fonts.googleapis.com https://fonts.bunny.net; ",
    "font-src data: https://fonts.gstatic.com https://fonts.bunny.net; img-src data: blob:; ",
    "media-src data: blob:; connect-src 'none'; frame-src 'none'; object-src 'none'; ",
    "worker-src 'none'; base-uri 'none'; form-action 'none'; frame-ancestors 'self'"
);

pub const MERMAID_SHELL_PATH: &str = "/mermaid-render-shell";

pub fn mermaid_shell_csp(origin: &str) -> String {
    format!(
        "sandbox allow-scripts; default-src 'none'; script-src {origin}; style-src 'unsafe-inline'; style-src-attr 'unsafe-inline'; img-src data:; font-src data:; connect-src 'none'; frame-src 'none'; object-src 'none'; worker-src 'none'; base-uri 'none'; form-action 'none'; frame-ancestors 'self'"
    )
}

pub fn page_csp(origin: &str, style_nonce: Option<&str>) -> String {
    let style_source = match style_nonce {
        Some(nonce) => format!("'self' 'nonce-{nonce}'"),
        None => "'self'".to_owned(),
    };
    format!(
        "default-src 'self'; script-src 'self'; style-src {style_source}; style-src-attr 'unsafe-inline'; img-src 'self' blob: data:; font-src 'self' data:; connect-src 'self'; worker-src 'self' blob:; frame-src {origin}{HTML_PREVIEW_SHELL_PATH} {origin}{MERMAID_SHELL_PATH} {origin}{VISUALIZE_SHELL_PATH}; frame-ancestors 'none'; base-uri 'none'; form-action 'self'; object-src 'none'"
    )
}

pub fn is_public_renderer_script(path: &str, method: &str, destination: Option<&str>) -> bool {
    method == "GET"
        && destination == Some("script")
        && matches!(
            path,
            "/vendor/mermaid/mermaid.min.js" | "/mermaid-render-frame.js"
        )
}

#[derive(Clone, Debug)]
pub struct ServedAsset {
    pub bytes: Vec<u8>,
    pub mime: &'static str,
    pub digest: String,
    pub etag: String,
}

#[derive(Clone, Debug)]
pub struct StaticCatalog {
    entries: BTreeMap<String, ServedAsset>,
}

const RAW_EMBEDDED_ASSETS: &[(&str, &str, &[u8])] =
    include!(concat!(env!("OUT_DIR"), "/routes.rs"));

const EMBEDDED_VISUALIZE_SHELL_TEMPLATE: &str =
    include_str!(concat!(env!("OUT_DIR"), "/visualize-shell.html"));
const EMBEDDED_VISUALIZE_RUNTIME_CSS: &str =
    include_str!(concat!(env!("OUT_DIR"), "/visualize-runtime.css"));
const EMBEDDED_VISUALIZE_RUNTIME_JS: &str =
    include_str!(concat!(env!("OUT_DIR"), "/visualize-runtime.js"));
const EMBEDDED_MERMAID_SHELL_TEMPLATE: &str =
    include_str!(concat!(env!("OUT_DIR"), "/mermaid-render-shell.html"));
const EMBEDDED_HTML_PREVIEW_SHELL: &[u8] =
    include_bytes!(concat!(env!("OUT_DIR"), "/html-preview-shell.html"));

static EMBEDDED_CATALOG: LazyLock<StaticCatalog> = LazyLock::new(|| {
    let raw = RAW_EMBEDDED_ASSETS
        .iter()
        .map(|&(url, mime, bytes)| (url.to_owned(), (bytes.to_vec(), mime)))
        .collect();
    StaticCatalog::from_raw(raw)
});

static EMBEDDED_VISUALIZE_SHELL: LazyLock<Vec<u8>> = LazyLock::new(|| {
    assemble_visualize_shell(
        EMBEDDED_VISUALIZE_SHELL_TEMPLATE,
        EMBEDDED_VISUALIZE_RUNTIME_CSS,
        EMBEDDED_VISUALIZE_RUNTIME_JS,
    )
});

static EMBEDDED_MERMAID_SHELL: LazyLock<Vec<u8>> = LazyLock::new(|| {
    assemble_mermaid_shell(EMBEDDED_MERMAID_SHELL_TEMPLATE, &EMBEDDED_CATALOG)
        .expect("embedded Mermaid shell scripts must match allowlist")
});

impl StaticCatalog {
    pub fn embedded() -> &'static Self {
        &EMBEDDED_CATALOG
    }

    pub fn from_raw(raw: BTreeMap<String, (Vec<u8>, &'static str)>) -> Self {
        let mut resolved: BTreeMap<String, (Vec<u8>, String)> = BTreeMap::new();
        let keys: Vec<String> = raw.keys().cloned().collect();
        for key in &keys {
            let mut seen = BTreeSet::new();
            resolve_entry(key, &raw, &mut resolved, &mut seen);
        }
        let entries = raw
            .into_iter()
            .map(|(path, (_, mime))| {
                let (bytes, digest) = resolved.remove(&path).expect("resolved entry");
                let etag = format!("\"sha256-{digest}\"");
                (
                    path,
                    ServedAsset {
                        bytes,
                        mime,
                        digest,
                        etag,
                    },
                )
            })
            .collect();
        Self { entries }
    }

    #[cfg(test)]
    pub fn load_from_web_dir(web_dir: &std::path::Path) -> Result<Self, String> {
        let layout_raw = std::fs::read(web_dir.join("assets.json"))
            .map_err(|error| format!("unable to read web/assets.json: {error}"))?;
        let mapping: BTreeMap<String, Value> = serde_json::from_slice(&layout_raw)
            .map_err(|error| format!("invalid web/assets.json: {error}"))?;
        Self::load_with_allowlist(
            web_dir,
            &mapping,
            include_str!("../../web-assets/public.txt")
                .lines()
                .filter(|line| !line.is_empty()),
        )
    }

    #[cfg(test)]
    pub fn load_with_allowlist<'a>(
        web_dir: &std::path::Path,
        mapping: &BTreeMap<String, Value>,
        allowlist: impl IntoIterator<Item = &'a str>,
    ) -> Result<Self, String> {
        let canonical_web = web_dir
            .canonicalize()
            .map_err(|error| format!("invalid web directory: {error}"))?;
        let mut raw: BTreeMap<String, (Vec<u8>, &'static str)> = BTreeMap::new();

        for url in allowlist {
            let default_rel = if url == "/" {
                "index.html"
            } else {
                url.trim_start_matches('/')
            };
            let paths: Vec<&str> = match mapping.get(url) {
                Some(Value::Array(list)) => {
                    if list.is_empty() {
                        return Err(format!("Empty web asset layout: {url}"));
                    }
                    let mut items = Vec::with_capacity(list.len());
                    for value in list {
                        let Some(item) = value.as_str() else {
                            return Err(format!("Invalid web asset layout: {url}"));
                        };
                        items.push(item);
                    }
                    items
                }
                Some(Value::String(item)) => vec![item.as_str()],
                None => vec![default_rel],
                _ => return Err(format!("Invalid web asset layout: {url}")),
            };
            let mut combined = Vec::new();
            for relative in paths {
                validate_relative_layout_path(url, relative)?;
                let target = canonical_web
                    .join(relative)
                    .canonicalize()
                    .map_err(|_| format!("Missing web asset file for {url}: {relative}"))?;
                if !target.starts_with(&canonical_web) || !target.is_file() {
                    return Err(format!("Invalid web asset target for {url}: {relative}"));
                }
                let bytes = std::fs::read(&target)
                    .map_err(|error| format!("Unable to read {relative}: {error}"))?;
                combined.extend_from_slice(&bytes);
            }
            if raw
                .insert(url.to_owned(), (combined, mime_for_public_path(url)))
                .is_some()
            {
                return Err(format!("Duplicate public asset route: {url}"));
            }
        }

        load_vendor_directory(
            &canonical_web,
            "vendor/katex/fonts",
            is_katex_font_name,
            &mut raw,
        )?;
        load_vendor_directory(
            &canonical_web,
            "vendor/pdfjs/cmaps",
            |name| is_safe_stem_ext(name, &[".bcmap"]),
            &mut raw,
        )?;
        load_vendor_directory(
            &canonical_web,
            "vendor/pdfjs/standard_fonts",
            |name| is_safe_stem_ext(name, &[".pfb", ".ttf"]),
            &mut raw,
        )?;

        Ok(Self::from_raw(raw))
    }

    pub fn get(&self, path: &str) -> Option<&ServedAsset> {
        self.entries.get(path)
    }

    pub fn current_version(&self, path: &str) -> Option<&str> {
        self.entries.get(path).map(|entry| entry.digest.as_str())
    }

    #[cfg(test)]
    pub fn contains_public_asset(&self, path: &str) -> bool {
        path != "/" && self.entries.contains_key(path)
    }
}

#[cfg(test)]
fn load_vendor_directory(
    canonical_web: &std::path::Path,
    folder: &str,
    predicate: impl Fn(&str) -> bool,
    raw: &mut BTreeMap<String, (Vec<u8>, &'static str)>,
) -> Result<(), String> {
    let dir = canonical_web.join(folder);
    if !dir.is_dir() {
        return Ok(());
    }
    let entries =
        std::fs::read_dir(&dir).map_err(|error| format!("Unable to read {folder}: {error}"))?;
    for entry in entries {
        let entry = entry.map_err(|error| format!("Unable to inspect {folder}: {error}"))?;
        let file_type = entry
            .file_type()
            .map_err(|error| format!("Unable to inspect file in {folder}: {error}"))?;
        if !file_type.is_file() {
            continue;
        }
        let file_name = entry.file_name();
        let Some(name) = file_name.to_str() else {
            continue;
        };
        if !predicate(name) {
            continue;
        }
        let target = entry
            .path()
            .canonicalize()
            .map_err(|error| format!("Unable to resolve {folder}/{name}: {error}"))?;
        if !target.starts_with(canonical_web) || !target.is_file() {
            return Err(format!("Vendor asset escaped web root: {folder}/{name}"));
        }
        let url = format!("/{folder}/{name}");
        let bytes = std::fs::read(&target)
            .map_err(|error| format!("Unable to read {folder}/{name}: {error}"))?;
        raw.insert(url.clone(), (bytes, mime_for_public_path(&url)));
    }
    Ok(())
}

#[cfg(test)]
pub fn validate_relative_layout_path(url: &str, relative: &str) -> Result<(), String> {
    if relative.is_empty()
        || relative.starts_with('/')
        || relative.contains('\\')
        || relative
            .split('/')
            .any(|part| part.is_empty() || part == "." || part == "..")
    {
        return Err(format!("Invalid web asset layout: {url}"));
    }
    Ok(())
}

#[cfg(test)]
pub fn is_safe_ident(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
}

#[cfg(test)]
pub fn is_katex_font_name(name: &str) -> bool {
    let Some(rest) = name.strip_prefix("KaTeX_") else {
        return false;
    };
    for ext in [".woff2", ".woff", ".ttf"] {
        if let Some(stem) = rest.strip_suffix(ext) {
            return is_safe_ident(stem);
        }
    }
    false
}

#[cfg(test)]
pub fn is_safe_stem_ext(name: &str, extensions: &[&str]) -> bool {
    for &ext in extensions {
        if let Some(stem) = name.strip_suffix(ext) {
            return is_safe_ident(stem);
        }
    }
    false
}

#[cfg(test)]
pub fn matches_katex_font_route(path: &str) -> bool {
    path.strip_prefix("/vendor/katex/fonts/")
        .is_some_and(is_katex_font_name)
}

#[cfg(test)]
pub fn matches_pdf_cmap_route(path: &str) -> bool {
    path.strip_prefix("/vendor/pdfjs/cmaps/")
        .is_some_and(|name| is_safe_stem_ext(name, &[".bcmap"]))
}

#[cfg(test)]
pub fn matches_pdf_font_route(path: &str) -> bool {
    path.strip_prefix("/vendor/pdfjs/standard_fonts/")
        .is_some_and(|name| is_safe_stem_ext(name, &[".pfb", ".ttf"]))
}

#[cfg(test)]
pub fn mime_for_public_path(url: &str) -> &'static str {
    if url == "/" {
        return "text/html; charset=utf-8";
    }
    if url.starts_with("/vendor/pdfjs/cmaps/") {
        return "application/octet-stream";
    }
    if url.starts_with("/vendor/pdfjs/standard_fonts/") {
        return if url.ends_with(".ttf") {
            "font/ttf"
        } else {
            "application/octet-stream"
        };
    }
    match url.rsplit('.').next() {
        Some("js" | "mjs") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("webmanifest") => "application/manifest+json",
        Some("png") => "image/png",
        Some("woff") => "font/woff",
        Some("woff2") => "font/woff2",
        Some("ttf") => "font/ttf",
        _ => "application/octet-stream",
    }
}

pub fn assemble_visualize_shell(template: &str, style_css: &str, runtime_js: &str) -> Vec<u8> {
    let mut source = template.to_owned();
    for (key, content) in [("STYLE", style_css), ("RUNTIME", runtime_js)] {
        let encoded = serde_json::to_string(content)
            .expect("valid string serialization")
            .replace('<', "\\u003c");
        source = source.replace(&format!("__{key}__"), &encoded);
    }
    source.into_bytes()
}

#[cfg(test)]
pub fn visualize_shell_bytes(web_dir: &std::path::Path) -> Result<Vec<u8>, String> {
    let shared = web_dir.join("shared");
    let template = std::fs::read_to_string(shared.join("visualize-shell.html"))
        .map_err(|error| format!("Missing visualize-shell.html: {error}"))?;
    let style = std::fs::read_to_string(shared.join("visualize-runtime.css"))
        .map_err(|error| format!("Missing visualize-runtime.css: {error}"))?;
    let runtime = std::fs::read_to_string(shared.join("visualize-runtime.js"))
        .map_err(|error| format!("Missing visualize-runtime.js: {error}"))?;
    Ok(assemble_visualize_shell(&template, &style, &runtime))
}

pub fn embedded_visualize_shell_bytes() -> &'static [u8] {
    &EMBEDDED_VISUALIZE_SHELL
}

pub fn assemble_mermaid_shell(template: &str, catalog: &StaticCatalog) -> Result<Vec<u8>, String> {
    let mut body = template.to_owned();
    for (relative, public) in [
        (
            "vendor/mermaid/mermaid.min.js",
            "/vendor/mermaid/mermaid.min.js",
        ),
        ("mermaid-render-frame.js", "/mermaid-render-frame.js"),
    ] {
        let Some(version) = catalog.current_version(public) else {
            return Err(format!("Missing fixed Mermaid shell script: {public}"));
        };
        let old = format!("src=\"{relative}\"");
        let new = format!("src=\"{relative}?v={version}\"");
        if body.matches(&old).count() != 1 {
            return Err(format!("Missing fixed Mermaid shell script: {public}"));
        }
        body = body.replace(&old, &new);
    }
    Ok(body.into_bytes())
}

pub fn embedded_mermaid_shell_bytes() -> &'static [u8] {
    &EMBEDDED_MERMAID_SHELL
}

pub fn embedded_html_preview_shell_bytes() -> &'static [u8] {
    EMBEDDED_HTML_PREVIEW_SHELL
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RewriteKind {
    Html,
    Manifest,
    Css,
    Js,
    None,
}

fn rewrite_kind(public_path: &str) -> RewriteKind {
    if public_path == "/" {
        RewriteKind::Html
    } else if matches!(
        public_path,
        "/manifest.webmanifest" | "/manifest-dark.webmanifest"
    ) {
        RewriteKind::Manifest
    } else if public_path.ends_with(".css") {
        RewriteKind::Css
    } else if (public_path.ends_with(".js") || public_path.ends_with(".mjs"))
        && !public_path.starts_with("/vendor/")
    {
        RewriteKind::Js
    } else {
        RewriteKind::None
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn resolve_entry(
    public_path: &str,
    raw: &BTreeMap<String, (Vec<u8>, &'static str)>,
    resolved: &mut BTreeMap<String, (Vec<u8>, String)>,
    seen: &mut BTreeSet<String>,
) -> (Vec<u8>, String) {
    if seen.is_empty()
        && let Some(cached) = resolved.get(public_path)
    {
        return cached.clone();
    }
    let source = &raw
        .get(public_path)
        .unwrap_or_else(|| panic!("unknown asset route: {public_path}"))
        .0;
    if seen.contains(public_path) {
        return (source.clone(), sha256_hex(source));
    }
    let kind = rewrite_kind(public_path);
    if kind == RewriteKind::None {
        let digest = sha256_hex(source);
        let entry = (source.clone(), digest);
        if seen.is_empty() {
            resolved.insert(public_path.to_owned(), entry.clone());
        }
        return entry;
    }

    seen.insert(public_path.to_owned());
    let mut rewrite_url = |url_bytes: &[u8]| -> Vec<u8> {
        let Ok(url_str) = std::str::from_utf8(url_bytes) else {
            return url_bytes.to_vec();
        };
        if !url_str.is_ascii() {
            return url_bytes.to_vec();
        }
        let (before_frag, fragment) = match url_str.split_once('#') {
            Some((head, frag)) => (head, Some(frag)),
            None => (url_str, None),
        };
        let (raw_path, query_opt) = match before_frag.split_once('?') {
            Some((p, q)) => (p, Some(q)),
            None => (before_frag, None),
        };
        let asset_path = if raw_path.starts_with('/') {
            raw_path.to_owned()
        } else if public_path == "/vendor/katex/katex.min.css" && raw_path.starts_with("fonts/") {
            format!("/vendor/katex/{raw_path}")
        } else {
            return url_bytes.to_vec();
        };

        if asset_path == "/" || seen.contains(&asset_path) || !raw.contains_key(&asset_path) {
            return url_bytes.to_vec();
        }

        let (_, sub_digest) = resolve_entry(&asset_path, raw, resolved, seen);
        let mut query_pairs = parse_query_preserving_first_key_order(query_opt.unwrap_or(""));
        query_pairs.retain(|(key, _)| key != VERSION_KEY);
        query_pairs.push((VERSION_KEY.to_owned(), sub_digest));

        let location = if raw_path.starts_with('/') {
            asset_path.as_str()
        } else {
            raw_path
        };
        let encoded_query = encode_query_pairs(&query_pairs);
        let mut out = String::with_capacity(location.len() + 1 + encoded_query.len() + 16);
        out.push_str(location);
        out.push('?');
        out.push_str(&encoded_query);
        if let Some(frag) = fragment {
            out.push('#');
            out.push_str(frag);
        }
        out.into_bytes()
    };

    let rendered = match kind {
        RewriteKind::Html => rewrite_html_bytes(source, &mut rewrite_url),
        RewriteKind::Manifest => rewrite_manifest_bytes(source, &mut rewrite_url),
        RewriteKind::Css => rewrite_css_bytes(source, &mut rewrite_url),
        RewriteKind::Js => rewrite_js_bytes(source, &mut rewrite_url),
        RewriteKind::None => unreachable!(),
    };
    seen.remove(public_path);

    let digest = sha256_hex(&rendered);
    let entry = (rendered, digest);
    if seen.is_empty() {
        resolved.insert(public_path.to_owned(), entry.clone());
    }
    entry
}

fn is_word_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

fn parse_query_preserving_first_key_order(query: &str) -> Vec<(String, String)> {
    if query.is_empty() {
        return Vec::new();
    }
    let mut keys: Vec<String> = Vec::new();
    let mut grouped: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for segment in query.split('&') {
        if segment.is_empty() {
            continue;
        }
        let (raw_k, raw_v) = match segment.split_once('=') {
            Some((k, v)) => (k, v),
            None => (segment, ""),
        };
        let k = decode_form_urlencoded(raw_k);
        let v = decode_form_urlencoded(raw_v);
        if !grouped.contains_key(&k) {
            keys.push(k.clone());
        }
        grouped.entry(k).or_default().push(v);
    }
    let mut out = Vec::new();
    for k in keys {
        if let Some(values) = grouped.remove(&k) {
            for v in values {
                out.push((k.clone(), v));
            }
        }
    }
    out
}

fn decode_form_urlencoded(input: &str) -> String {
    let replaced = input.replace('+', " ");
    percent_encoding::percent_decode_str(&replaced)
        .decode_utf8_lossy()
        .into_owned()
}

fn encode_form_component(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char);
            }
            b' ' => out.push('+'),
            _ => {
                out.push('%');
                out.push_str(&format!("{byte:02X}"));
            }
        }
    }
    out
}

fn encode_query_pairs(pairs: &[(String, String)]) -> String {
    pairs
        .iter()
        .map(|(k, v)| format!("{}={}", encode_form_component(k), encode_form_component(v)))
        .collect::<Vec<_>>()
        .join("&")
}

fn rewrite_html_bytes(source: &[u8], mut rewrite: impl FnMut(&[u8]) -> Vec<u8>) -> Vec<u8> {
    const ATTRS: &[&[u8]] = &[
        b"data-bridge-src",
        b"data-bridge-href",
        b"data-icon-light",
        b"data-icon-dark",
        b"src",
        b"href",
    ];
    let mut out = Vec::with_capacity(source.len() + 2048);
    let mut i = 0;
    while i < source.len() {
        let mut matched: Option<(usize, usize, u8)> = None;
        if i == 0 || !is_word_byte(source[i - 1]) {
            for attr in ATTRS {
                if source[i..].starts_with(attr) {
                    let mut j = i + attr.len();
                    while j < source.len() && source[j].is_ascii_whitespace() {
                        j += 1;
                    }
                    if j < source.len() && source[j] == b'=' {
                        j += 1;
                        while j < source.len() && source[j].is_ascii_whitespace() {
                            j += 1;
                        }
                        if j < source.len() && (source[j] == b'"' || source[j] == b'\'') {
                            let quote = source[j];
                            let url_start = j + 1;
                            if url_start < source.len() && source[url_start] == b'/' {
                                let mut url_end = url_start;
                                while url_end < source.len()
                                    && source[url_end] != b'"'
                                    && source[url_end] != b'\''
                                {
                                    url_end += 1;
                                }
                                if url_end > url_start
                                    && url_end < source.len()
                                    && (source[url_end] == b'"' || source[url_end] == b'\'')
                                {
                                    matched = Some((url_start, url_end, source[url_end]));
                                    let _ = quote;
                                    break;
                                }
                            }
                        }
                    }
                }
            }
        }
        if let Some((url_start, url_end, closing_quote)) = matched {
            out.extend_from_slice(&source[i..url_start]);
            out.extend_from_slice(&rewrite(&source[url_start..url_end]));
            out.push(closing_quote);
            i = url_end + 1;
        } else {
            out.push(source[i]);
            i += 1;
        }
    }
    out
}

fn rewrite_manifest_bytes(source: &[u8], mut rewrite: impl FnMut(&[u8]) -> Vec<u8>) -> Vec<u8> {
    const KEYS: &[&[u8]] = &[b"\"src\"", b"\"href\""];
    let mut out = Vec::with_capacity(source.len() + 256);
    let mut i = 0;
    while i < source.len() {
        let mut matched: Option<(usize, usize)> = None;
        for key in KEYS {
            if source[i..].starts_with(key) {
                let mut j = i + key.len();
                while j < source.len() && source[j].is_ascii_whitespace() {
                    j += 1;
                }
                if j < source.len() && source[j] == b':' {
                    j += 1;
                    while j < source.len() && source[j].is_ascii_whitespace() {
                        j += 1;
                    }
                    if j < source.len() && source[j] == b'"' {
                        let url_start = j + 1;
                        if url_start < source.len() && source[url_start] == b'/' {
                            let mut url_end = url_start;
                            while url_end < source.len()
                                && source[url_end] != b'"'
                                && source[url_end] != b' '
                            {
                                url_end += 1;
                            }
                            if url_end > url_start
                                && url_end < source.len()
                                && source[url_end] == b'"'
                            {
                                matched = Some((url_start, url_end));
                                break;
                            }
                        }
                    }
                }
            }
        }
        if let Some((url_start, url_end)) = matched {
            out.extend_from_slice(&source[i..url_start]);
            out.extend_from_slice(&rewrite(&source[url_start..url_end]));
            out.push(b'"');
            i = url_end + 1;
        } else {
            out.push(source[i]);
            i += 1;
        }
    }
    out
}

fn rewrite_css_bytes(source: &[u8], mut rewrite: impl FnMut(&[u8]) -> Vec<u8>) -> Vec<u8> {
    let mut out = Vec::with_capacity(source.len() + 4096);
    let mut i = 0;
    while i < source.len() {
        if source[i..].starts_with(b"url(") {
            let after_paren = i + 4;
            let (quote, url_start) = if after_paren < source.len()
                && (source[after_paren] == b'"' || source[after_paren] == b'\'')
            {
                (Some(source[after_paren]), after_paren + 1)
            } else {
                (None, after_paren)
            };
            let mut url_end = url_start;
            while url_end < source.len()
                && source[url_end] != b')'
                && source[url_end] != b'"'
                && source[url_end] != b'\''
            {
                url_end += 1;
            }
            let valid_close = if let Some(q) = quote {
                url_end > url_start
                    && url_end + 1 < source.len()
                    && source[url_end] == q
                    && source[url_end + 1] == b')'
            } else {
                url_end > url_start && url_end < source.len() && source[url_end] == b')'
            };
            if valid_close {
                out.extend_from_slice(b"url(");
                if let Some(q) = quote {
                    out.push(q);
                }
                out.extend_from_slice(&rewrite(&source[url_start..url_end]));
                if let Some(q) = quote {
                    out.push(q);
                    out.push(b')');
                    i = url_end + 2;
                } else {
                    out.push(b')');
                    i = url_end + 1;
                }
                continue;
            }
        }
        out.push(source[i]);
        i += 1;
    }
    out
}

fn has_js_asset_extension(path: &[u8]) -> bool {
    for ext in [
        &b".js"[..],
        &b".mjs"[..],
        &b".css"[..],
        &b".png"[..],
        &b".webmanifest"[..],
    ] {
        if path.len() > ext.len() && path.ends_with(ext) {
            return true;
        }
    }
    false
}

fn rewrite_js_bytes(source: &[u8], mut rewrite: impl FnMut(&[u8]) -> Vec<u8>) -> Vec<u8> {
    let mut out = Vec::with_capacity(source.len() + 512);
    let mut i = 0;
    while i < source.len() {
        let byte = source[i];
        if (byte == b'"' || byte == b'\'') && i + 1 < source.len() && source[i + 1] == b'/' {
            let url_start = i + 1;
            let mut path_end = url_start + 1;
            while path_end < source.len()
                && source[path_end] != b'"'
                && source[path_end] != b'\''
                && !source[path_end].is_ascii_whitespace()
                && source[path_end] != b'?'
            {
                path_end += 1;
            }
            if has_js_asset_extension(&source[url_start..path_end]) {
                let mut url_end = path_end;
                if url_end < source.len() && source[url_end] == b'?' {
                    url_end += 1;
                    while url_end < source.len()
                        && source[url_end] != b'"'
                        && source[url_end] != b'\''
                    {
                        url_end += 1;
                    }
                }
                if url_end < source.len() && (source[url_end] == b'"' || source[url_end] == b'\'') {
                    let closing_quote = source[url_end];
                    out.push(byte);
                    out.extend_from_slice(&rewrite(&source[url_start..url_end]));
                    out.push(closing_quote);
                    i = url_end + 1;
                    continue;
                }
            }
        }
        out.push(byte);
        i += 1;
    }
    out
}

pub fn generate_style_nonce() -> String {
    let raw = hex::decode(bridge_storage::secret()).expect("64-char hex secret");
    URL_SAFE_NO_PAD.encode(&raw[..24])
}

pub fn inject_style_nonce(html: &[u8], nonce: &str) -> Vec<u8> {
    const HEAD: &[u8] = b"<head>";
    let Some(pos) = html.windows(HEAD.len()).position(|window| window == HEAD) else {
        return html.to_vec();
    };
    let meta = format!("<head><meta name=\"bridge-style-nonce\" content=\"{nonce}\">");
    let mut out = Vec::with_capacity(html.len() + meta.len());
    out.extend_from_slice(&html[..pos]);
    out.extend_from_slice(meta.as_bytes());
    out.extend_from_slice(&html[pos + HEAD.len()..]);
    out
}

pub fn is_immutable_version_query(raw_query: Option<&str>, expected_digest: &str) -> bool {
    let Some(query) = raw_query else {
        return false;
    };
    if query.is_empty() {
        return false;
    }
    let mut segments = query.split('&').filter(|seg| !seg.is_empty());
    let Some(only) = segments.next() else {
        return false;
    };
    if segments.next().is_some() {
        return false;
    }
    let Some((raw_k, raw_v)) = only.split_once('=') else {
        return false;
    };
    decode_form_urlencoded(raw_k) == VERSION_KEY && decode_form_urlencoded(raw_v) == expected_digest
}

pub fn if_none_match_matches(header_value: Option<&str>, etag: &str) -> bool {
    let Some(validators) = header_value else {
        return false;
    };
    validators.split(',').any(|raw| {
        let tag = raw.trim();
        tag == "*" || tag.strip_prefix("W/").unwrap_or(tag) == etag
    })
}

pub async fn get(
    axum::extract::State(service): axum::extract::State<crate::api::Shared>,
    uri: Uri,
    headers: HeaderMap,
) -> Response {
    serve_from_catalog(StaticCatalog::embedded(), &service.origin, &uri, &headers)
}

pub async fn visualize_shell(uri: Uri) -> Response {
    if uri.query().is_some_and(|query| !query.is_empty()) {
        return crate::api::error(StatusCode::METHOD_NOT_ALLOWED, "请求方式无效");
    }
    shell_response(
        embedded_visualize_shell_bytes().to_vec(),
        VISUALIZE_SHELL_CSP,
    )
}

pub async fn mermaid_shell(
    axum::extract::State(service): axum::extract::State<crate::api::Shared>,
    uri: Uri,
) -> Response {
    if uri.query().is_some_and(|query| !query.is_empty()) {
        return crate::api::error(StatusCode::METHOD_NOT_ALLOWED, "请求方式无效");
    }
    let csp = mermaid_shell_csp(&service.origin);
    shell_response(embedded_mermaid_shell_bytes().to_vec(), &csp)
}

pub async fn html_preview_shell(uri: Uri) -> Response {
    if uri.query().is_some_and(|query| !query.is_empty()) {
        return crate::api::error(StatusCode::METHOD_NOT_ALLOWED, "请求方式无效");
    }
    shell_response(
        embedded_html_preview_shell_bytes().to_vec(),
        HTML_PREVIEW_SHELL_CSP,
    )
}

pub fn serve_from_catalog(
    catalog: &StaticCatalog,
    origin: &str,
    uri: &Uri,
    request_headers: &HeaderMap,
) -> Response {
    let path = uri.path();
    let Some(entry) = catalog.get(path) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    if path == "/" {
        let nonce = generate_style_nonce();
        let body = inject_style_nonce(&entry.bytes, &nonce);
        let csp = page_csp(origin, Some(&nonce));
        let mut response = Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, entry.mime)
            .header(header::CACHE_CONTROL, "no-store")
            .header(header::VARY, "Accept-Encoding")
            .header(header::CONTENT_LENGTH, body.len())
            .body(axum::body::Body::from(body))
            .expect("valid HTML response");
        if let Ok(csp_val) = HeaderValue::from_str(&csp) {
            response
                .headers_mut()
                .insert(header::CONTENT_SECURITY_POLICY, csp_val);
        }
        return response;
    }

    let cache_control = if is_immutable_version_query(uri.query(), &entry.digest) {
        "public, max-age=31536000, immutable"
    } else {
        "no-cache"
    };
    let if_none_match = request_headers
        .get(header::IF_NONE_MATCH)
        .and_then(|value| value.to_str().ok());

    if if_none_match_matches(if_none_match, &entry.etag) {
        let mut response = Response::builder()
            .status(StatusCode::NOT_MODIFIED)
            .header(header::CONTENT_TYPE, entry.mime)
            .header(header::CACHE_CONTROL, cache_control)
            .header(header::VARY, "Accept-Encoding")
            .header(header::ETAG, &entry.etag)
            // Keep the 304 body size unknown so Axum does not synthesize
            // Content-Length: 0 after the middleware removed the header.
            .body(axum::body::Body::from_stream(stream::unfold(
                (),
                |_| async { None::<(Result<Vec<u8>, std::convert::Infallible>, ())> },
            )))
            .expect("valid 304 response");
        response.headers_mut().remove(header::CONTENT_LENGTH);
        return response;
    }

    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, entry.mime)
        .header(header::CACHE_CONTROL, cache_control)
        .header(header::VARY, "Accept-Encoding")
        .header(header::ETAG, &entry.etag)
        .header(header::CONTENT_LENGTH, entry.bytes.len())
        .body(axum::body::Body::from(entry.bytes.clone()))
        .expect("valid static asset response")
}

pub fn shell_response(body: Vec<u8>, csp: &str) -> Response {
    let mut response = Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "text/html; charset=utf-8")
        .header(header::CACHE_CONTROL, "no-store")
        .header(header::VARY, "Accept-Encoding")
        .header(header::X_FRAME_OPTIONS, "SAMEORIGIN")
        .header(header::CONTENT_LENGTH, body.len())
        .body(axum::body::Body::from(body))
        .expect("valid shell response");
    if let Ok(csp_val) = HeaderValue::from_str(csp) {
        response
            .headers_mut()
            .insert(header::CONTENT_SECURITY_POLICY, csp_val);
    }
    response
}

#[cfg(test)]
pub fn repo_web_dir() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../web")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::{collections::HashSet, fs};

    fn extract_html_urls(bytes: &[u8]) -> Vec<String> {
        let mut urls = Vec::new();
        let _ = rewrite_html_bytes(bytes, |url| {
            urls.push(String::from_utf8(url.to_vec()).unwrap());
            url.to_vec()
        });
        urls
    }

    fn extract_css_urls(bytes: &[u8]) -> Vec<String> {
        let mut urls = Vec::new();
        let _ = rewrite_css_bytes(bytes, |url| {
            urls.push(String::from_utf8(url.to_vec()).unwrap());
            url.to_vec()
        });
        urls
    }

    #[test]
    fn public_allowlist_and_resource_layout_match_fixed_web_contract() {
        let expected: HashSet<&str> = [
            "/",
            "/bootstrap.js",
            "/host.js",
            "/cloud-web.js",
            "/layout.js",
            "/permissions.js",
            "/downloads.js",
            "/downloads.css",
            "/client-icons/codex.png",
            "/client-icons/claude.png",
            "/client-icons/deepseek.png",
            "/client-icons/zcode.png",
            "/client-icons/antigravity.png",
            "/client-navigation.js",
            "/client-navigation.css",
            "/client-lifecycle.js",
            "/client-lifecycle.css",
            "/desktop-sessions.js",
            "/client-accounts.js",
            "/cli-access.js",
            "/wsl-accounts.js",
            "/desktop-sessions.css",
            "/vendor/xterm/xterm.js",
            "/vendor/xterm/addon-fit.js",
            "/vendor/xterm/xterm.css",
            "/command-terminal-panel.js",
            "/list-sync.js",
            "/agents-panel.js",
            "/side-chat.js",
            "/terminal-panel.js",
            "/floating-panel.js",
            "/project-picker.js",
            "/git-panel.js",
            "/file-actions.js",
            "/code-syntax.js",
            "/workbench.js",
            "/source-view.js",
            "/pdf-preview.js",
            "/html-preview.js",
            "/vendor/pdfjs/pdf.min.mjs",
            "/vendor/pdfjs/pdf.worker.min.mjs",
            "/vendor/prism/source-view.min.js",
            "/image-viewer.js",
            "/workbench.css",
            "/i18n.js",
            "/app.js",
            "/composer-toolbar-editor.css",
            "/composer-toolbar-editor.js",
            "/modes.js",
            "/attachments.js",
            "/activity.js",
            "/fast-mode.js",
            "/accounts.js",
            "/account.js",
            "/account.css",
            "/presentation.js",
            "/presentation.css",
            "/markdown.js",
            "/message-actions.js",
            "/timeline.js",
            "/vendor/markdown-it.min.js",
            "/vendor/texmath.js",
            "/mermaid-renderer.js",
            "/mermaid-render-frame.js",
            "/vendor/mermaid/mermaid.min.js",
            "/mermaid-viewer.js",
            "/mermaid-viewer.css",
            "/mermaid-cards.js",
            "/mermaid-cards.css",
            "/vendor/katex/katex.min.js",
            "/vendor/katex/katex.min.css",
            "/style.css",
            "/manifest.webmanifest",
            "/icon.png",
            "/icon-ui.png",
            "/icon-favicon.png",
            "/icon-touch.png",
            "/icon-192.png",
            "/manifest-dark.webmanifest",
            "/icon-dark.png",
            "/icon-ui-dark.png",
            "/icon-favicon-dark.png",
            "/icon-touch-dark.png",
            "/icon-192-dark.png",
        ]
        .into_iter()
        .collect();

        let public_lines: HashSet<&str> = include_str!("../../web-assets/public.txt")
            .lines()
            .filter(|line| !line.is_empty())
            .collect();
        assert_eq!(public_lines, expected);

        let web_dir = repo_web_dir().canonicalize().unwrap();
        let disk_catalog = StaticCatalog::load_from_web_dir(&web_dir).unwrap();
        let embedded = StaticCatalog::embedded();

        for route in &expected {
            let disk_entry = disk_catalog.get(route).unwrap_or_else(|| panic!("{route}"));
            let emb_entry = embedded.get(route).unwrap_or_else(|| panic!("{route}"));
            assert_eq!(disk_entry.mime, emb_entry.mime, "{route}");
            assert_eq!(disk_entry.digest, emb_entry.digest, "{route}");
            assert_eq!(disk_entry.bytes, emb_entry.bytes, "{route}");
        }

        for unlisted in [
            "/index.html",
            "/assets.json",
            "/shell/app.js",
            "/features/chat/permissions.js",
            "/../package.json",
            "/vendor/katex/fonts/../../package.json",
            "/vendor/katex/fonts/KaTeX_Main.js",
            "/vendor/pdfjs/cmaps/../LICENSE",
            "/vendor/pdfjs/cmaps/sample.js",
            "/vendor/pdfjs/standard_fonts/../LICENSE",
            "/vendor/pdfjs/standard_fonts/sample.js",
        ] {
            assert!(embedded.get(unlisted).is_none(), "{unlisted}");
            assert!(!matches_katex_font_route(unlisted), "{unlisted}");
            assert!(!matches_pdf_cmap_route(unlisted), "{unlisted}");
            assert!(!matches_pdf_font_route(unlisted), "{unlisted}");
        }

        for item in fs::read_dir(web_dir.join("vendor/katex/fonts")).unwrap() {
            let item = item.unwrap();
            let name = item.file_name().into_string().unwrap();
            if name.ends_with(".woff") || name.ends_with(".woff2") || name.ends_with(".ttf") {
                let route = format!("/vendor/katex/fonts/{name}");
                assert!(matches_katex_font_route(&route), "{route}");
                assert!(embedded.get(&route).is_some(), "{route}");
            }
        }
        for item in fs::read_dir(web_dir.join("vendor/pdfjs/cmaps")).unwrap() {
            let item = item.unwrap();
            let name = item.file_name().into_string().unwrap();
            if name.ends_with(".bcmap") {
                let route = format!("/vendor/pdfjs/cmaps/{name}");
                assert!(matches_pdf_cmap_route(&route), "{route}");
                assert!(embedded.get(&route).is_some(), "{route}");
            }
        }
        for item in fs::read_dir(web_dir.join("vendor/pdfjs/standard_fonts")).unwrap() {
            let item = item.unwrap();
            let name = item.file_name().into_string().unwrap();
            if name.ends_with(".pfb") || name.ends_with(".ttf") {
                let route = format!("/vendor/pdfjs/standard_fonts/{name}");
                assert!(matches_pdf_font_route(&route), "{route}");
                assert!(embedded.get(&route).is_some(), "{route}");
            }
        }
    }

    #[test]
    fn real_index_and_katex_stylesheet_version_every_public_asset_reference() {
        let catalog = StaticCatalog::embedded();
        let index = catalog.get("/").unwrap();
        let mut referenced = HashSet::new();
        for url in extract_html_urls(&index.bytes) {
            let (path, query) = url.split_once('?').unwrap_or((&url, ""));
            if catalog.contains_public_asset(path) {
                referenced.insert(path.to_owned());
                assert_eq!(
                    query,
                    format!("v={}", catalog.current_version(path).unwrap()),
                    "{url}"
                );
            }
        }
        assert!(
            referenced.len() >= 50,
            "expected >= 50 versioned references in index.html, got {}",
            referenced.len()
        );

        let katex = catalog.get("/vendor/katex/katex.min.css").unwrap();
        let fonts: Vec<String> = extract_css_urls(&katex.bytes)
            .into_iter()
            .filter(|url| url.starts_with("fonts/"))
            .collect();
        assert!(fonts.len() >= 20, "expected >= 20 KaTeX font URLs");
        for url in fonts {
            let (name, query) = url.split_once('?').expect("versioned font URL");
            let public_font = format!("/vendor/katex/{name}");
            assert_eq!(
                query,
                format!("v={}", catalog.current_version(&public_font).unwrap()),
                "{url}"
            );
        }
    }

    #[test]
    fn version_is_content_addressed_and_rewrites_bare_tagged_theme_and_js_references() {
        let temp = tempfile::tempdir().unwrap();
        let web = temp.path();
        fs::write(web.join("app.js"), b"const icon = \"/icon-ui.png\";\n").unwrap();
        fs::write(web.join("z-base.css"), b".chat { color: blue; }\n").unwrap();
        fs::write(
            web.join("a-mobile.css"),
            "/* 手机覆盖 */\n.chat { color: red; }\n".as_bytes(),
        )
        .unwrap();
        let binary_png = b"\x89PNG\r\n\x1a\n/app.js\"\x00";
        fs::write(web.join("icon-ui.png"), binary_png).unwrap();
        fs::write(web.join("icon-ui-dark.png"), b"dark-v1").unwrap();
        fs::write(
            web.join("manifest.webmanifest"),
            r#"{"icons":[{"src":"/icon-ui.png"}]}"#,
        )
        .unwrap();
        fs::write(
            web.join("manifest-dark.webmanifest"),
            r#"{"icons":[{"src":"/icon-ui-dark.png"}]}"#,
        )
        .unwrap();
        fs::write(
            web.join("index.html"),
            concat!(
                "<head><link href=\"/style.css?v=20260101\">",
                "<link rel=\"manifest\" data-icon-light=\"/manifest.webmanifest\" data-icon-dark=\"/manifest-dark.webmanifest\"></head>",
                "<body><img src=\"/icon-ui.png\" data-icon-light=\"/icon-ui.png\" data-icon-dark=\"/icon-ui-dark.png\">",
                "<script src=\"/app.js?v=20260101\"></script></body>"
            ),
        )
        .unwrap();
        fs::write(web.join("private.css"), b"secret").unwrap();

        let mapping: BTreeMap<String, Value> = serde_json::from_value(json!({
            "/": "index.html",
            "/app.js": "app.js",
            "/style.css": ["z-base.css", "a-mobile.css"],
            "/icon-ui.png": "icon-ui.png",
            "/icon-ui-dark.png": "icon-ui-dark.png",
            "/manifest.webmanifest": "manifest.webmanifest",
            "/manifest-dark.webmanifest": "manifest-dark.webmanifest",
            "/private.css": "private.css",
            "/features/private.css": "private.css"
        }))
        .unwrap();
        let allowlist = [
            "/",
            "/app.js",
            "/style.css",
            "/icon-ui.png",
            "/icon-ui-dark.png",
            "/manifest.webmanifest",
            "/manifest-dark.webmanifest",
        ];

        let first = StaticCatalog::load_with_allowlist(web, &mapping, allowlist).unwrap();
        assert!(first.get("/private.css").is_none());
        assert!(first.get("/features/private.css").is_none());
        assert_eq!(first.get("/icon-ui.png").unwrap().bytes, binary_png);

        let expected_css = [
            &b".chat { color: blue; }\n"[..],
            "/* 手机覆盖 */\n.chat { color: red; }\n".as_bytes(),
        ]
        .concat();
        assert_eq!(first.get("/style.css").unwrap().bytes, expected_css);
        assert_eq!(
            first.current_version("/style.css").unwrap(),
            sha256_hex(&expected_css)
        );

        let html = String::from_utf8(first.get("/").unwrap().bytes.clone()).unwrap();
        assert!(!html.contains("20260101"));
        for route in allowlist {
            if route != "/" {
                let version = first.current_version(route).unwrap();
                assert_eq!(version.len(), 64);
                assert!(
                    html.contains(&format!("{route}?v={version}")),
                    "missing {route} in {html}"
                );
            }
        }

        let dark_manifest: Value =
            serde_json::from_slice(&first.get("/manifest-dark.webmanifest").unwrap().bytes)
                .unwrap();
        assert_eq!(
            dark_manifest["icons"][0]["src"],
            format!(
                "/icon-ui-dark.png?v={}",
                first.current_version("/icon-ui-dark.png").unwrap()
            )
        );

        let app_before = first.get("/app.js").unwrap().clone();
        assert_eq!(app_before.digest, sha256_hex(&app_before.bytes));
        assert!(
            String::from_utf8_lossy(&app_before.bytes).contains(&format!(
                "/icon-ui.png?v={}",
                first.current_version("/icon-ui.png").unwrap()
            ))
        );

        // Dependency update propagates to parent JS and HTML, and rollback restores exact digest.
        fs::write(web.join("icon-ui.png"), b"icon-v2").unwrap();
        let updated = StaticCatalog::load_with_allowlist(web, &mapping, allowlist).unwrap();
        let app_after = updated.get("/app.js").unwrap();
        assert_ne!(app_before.bytes, app_after.bytes);
        assert_ne!(app_before.digest, app_after.digest);
        assert_ne!(
            first.get("/").unwrap().digest,
            updated.get("/").unwrap().digest
        );

        fs::write(web.join("icon-ui.png"), binary_png).unwrap();
        let rolled_back = StaticCatalog::load_with_allowlist(web, &mapping, allowlist).unwrap();
        assert_eq!(rolled_back.get("/app.js").unwrap().bytes, app_before.bytes);
        assert_eq!(
            rolled_back.get("/app.js").unwrap().digest,
            app_before.digest
        );
        assert_eq!(
            rolled_back.get("/").unwrap().digest,
            first.get("/").unwrap().digest
        );
    }

    #[test]
    fn layout_validation_rejects_traversal_backslashes_and_empty_bundles() {
        let temp = tempfile::tempdir().unwrap();
        let web = temp.path();
        fs::write(web.join("index.html"), b"ok").unwrap();

        for bad in [
            json!({"/": []}),
            json!({"/": "../outside.html"}),
            json!({"/": "/absolute.html"}),
            json!({"/": "sub\\file.html"}),
        ] {
            let mapping: BTreeMap<String, Value> = serde_json::from_value(bad).unwrap();
            assert!(StaticCatalog::load_with_allowlist(web, &mapping, ["/"]).is_err());
        }
    }

    #[test]
    fn visualize_and_mermaid_shells_match_source_templates() {
        let web_dir = repo_web_dir().canonicalize().unwrap();
        let disk_visualize = visualize_shell_bytes(&web_dir).unwrap();
        assert_eq!(embedded_visualize_shell_bytes(), disk_visualize.as_slice());
        let text = std::str::from_utf8(&disk_visualize).unwrap();
        assert!(!text.contains("__STYLE__"));
        assert!(!text.contains("__RUNTIME__"));
        assert!(text.contains("bridge-visualize-content"));

        let mermaid = std::str::from_utf8(embedded_mermaid_shell_bytes()).unwrap();
        let catalog = StaticCatalog::embedded();
        assert!(mermaid.contains(&format!(
            "src=\"vendor/mermaid/mermaid.min.js?v={}\"",
            catalog
                .current_version("/vendor/mermaid/mermaid.min.js")
                .unwrap()
        )));
        assert!(mermaid.contains(&format!(
            "src=\"mermaid-render-frame.js?v={}\"",
            catalog.current_version("/mermaid-render-frame.js").unwrap()
        )));
    }
}
