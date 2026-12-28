//! Fixed public web URLs, preview shells and relay admin static assets.

use crate::stream::{RelayError, RelayResult};
use flate2::{Compression, write::GzEncoder};
use sha2::{Digest, Sha256};
use std::io::Write;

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

pub fn is_public_renderer_script(path: &str, method: &str, destination: Option<&str>) -> bool {
    method == "GET"
        && destination == Some("script")
        && matches!(
            path,
            "/vendor/mermaid/mermaid.min.js" | "/mermaid-render-frame.js"
        )
}

// Generated from the same ordered public routes as the Linux CLI Gateway.
// The authenticated page and preview shells never enter the static dispatcher.
const ASSETS: &[(&str, &str, &[u8])] = include!(concat!(env!("OUT_DIR"), "/routes.rs"));

fn embedded(path: &str) -> Option<(&'static [u8], &'static str)> {
    let index = ASSETS.binary_search_by_key(&path, |row| row.0).ok()?;
    let (_, mime, bytes) = ASSETS[index];
    Some((bytes, mime))
}

pub struct AssetCatalog;

impl AssetCatalog {
    pub fn relay_web_asset(&self, name: &str) -> Option<(Vec<u8>, &'static str)> {
        let (bytes, mime): (&[u8], _) = match name {
            "admin.html" => (
                include_bytes!("../../../relay/web/admin.html"),
                "text/html; charset=utf-8",
            ),
            "admin.js" => (
                include_bytes!("../../../relay/web/admin.js"),
                "text/javascript; charset=utf-8",
            ),
            "index.html" => (
                include_bytes!("../../../relay/web/index.html"),
                "text/html; charset=utf-8",
            ),
            "pair.js" => (
                include_bytes!("../../../relay/web/pair.js"),
                "text/javascript; charset=utf-8",
            ),
            "mode.js" => (
                include_bytes!("../../../relay/web/mode.js"),
                "text/javascript; charset=utf-8",
            ),
            _ => return None,
        };
        Some((bytes.to_vec(), mime))
    }

    pub fn workbench_index_html(&self) -> RelayResult<String> {
        let (bytes, _) =
            embedded("/").ok_or_else(|| RelayError::value("Missing workbench page"))?;
        let html =
            std::str::from_utf8(bytes).map_err(|_| RelayError::value("Invalid workbench page"))?;
        Ok(html.replacen(
            "<head>",
            "<head><script src=\"/relay/mode.js\"></script>",
            1,
        ))
    }

    pub fn static_asset(&self, public_path: &str) -> Option<(Vec<u8>, &'static str)> {
        if matches!(
            public_path,
            "/" | "/index.html"
                | HTML_PREVIEW_SHELL_PATH
                | VISUALIZE_SHELL_PATH
                | MERMAID_SHELL_PATH
        ) {
            return None;
        }
        let (bytes, mime) = embedded(public_path)?;
        Some((bytes.to_vec(), mime))
    }

    pub fn html_preview_shell(&self) -> &'static [u8] {
        include_bytes!(concat!(env!("OUT_DIR"), "/html-preview-shell.html"))
    }

    pub fn visualize_shell(&self) -> RelayResult<Vec<u8>> {
        let mut source = include_str!(concat!(env!("OUT_DIR"), "/visualize-shell.html")).to_owned();
        for (key, content) in [
            (
                "STYLE",
                include_str!(concat!(env!("OUT_DIR"), "/visualize-runtime.css")),
            ),
            (
                "RUNTIME",
                include_str!(concat!(env!("OUT_DIR"), "/visualize-runtime.js")),
            ),
        ] {
            let encoded = serde_json::to_string(&content)
                .map_err(|err| RelayError::value(err.to_string()))?
                .replace('<', "\\u003c");
            source = source.replace(&format!("__{key}__"), &encoded);
        }
        Ok(source.into_bytes())
    }

    pub fn mermaid_shell(&self) -> RelayResult<Vec<u8>> {
        let mut body =
            include_str!(concat!(env!("OUT_DIR"), "/mermaid-render-shell.html")).to_owned();
        for (relative, public) in [
            (
                "vendor/mermaid/mermaid.min.js",
                "/vendor/mermaid/mermaid.min.js",
            ),
            ("mermaid-render-frame.js", "/mermaid-render-frame.js"),
        ] {
            let Some((asset_bytes, _)) = self.static_asset(public) else {
                return Err(RelayError::value(format!(
                    "Missing fixed Mermaid shell script: {public}"
                )));
            };
            let version = hex::encode(Sha256::digest(&asset_bytes));
            let old = format!("src=\"{relative}\"");
            let new = format!("src=\"{relative}?v={version}\"");
            if body.matches(&old).count() != 1 {
                return Err(RelayError::value(format!(
                    "Missing fixed Mermaid shell script: {public}"
                )));
            }
            body = body.replace(&old, &new);
        }
        Ok(body.into_bytes())
    }
}

pub fn maybe_gzip(body: &[u8], mime: &str, accept_encoding: Option<&str>) -> Option<Vec<u8>> {
    if body.len() <= 1024 {
        return None;
    }
    let compressible = mime.starts_with("text/")
        || mime.starts_with("application/javascript")
        || mime.starts_with("application/json");
    if !compressible {
        return None;
    }
    let accepts_gzip = accept_encoding.is_some_and(|raw| {
        raw.split(',').any(|part| {
            let mut segments = part.trim().split(';');
            let coding = segments.next().unwrap_or("").trim();
            if !coding.eq_ignore_ascii_case("gzip") {
                return false;
            }
            !segments.any(|param| {
                param
                    .trim()
                    .strip_prefix("q=")
                    .and_then(|q| q.parse::<f32>().ok())
                    .is_some_and(|q| q <= 0.0)
            })
        })
    });
    if !accepts_gzip {
        return None;
    }
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(body).ok()?;
    encoder.finish().ok()
}
