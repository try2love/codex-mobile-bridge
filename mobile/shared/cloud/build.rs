//! Pack the gateway's public asset map with content-addressed URLs for the cloud workbench.
use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    env, fs,
    path::{Component, Path, PathBuf},
};
use url::form_urlencoded;

#[path = "../../../rust/web-assets/renderers.rs"]
mod renderers;

const VERSION_KEY: &str = "v";
const INJECTED_HOST_SCRIPT: &[u8] = b"<head><script src=\"/cmb-cloud-host.js\"></script>";

const STATIC_ASSETS: &[(&str, &str, &str)] = &[
    ("/", "index.html", "text/html; charset=utf-8"),
    ("/index.html", "index.html", "text/html; charset=utf-8"),
    (
        "/file-actions.js",
        "file-actions.js",
        "text/javascript; charset=utf-8",
    ),
    (
        "/composer-toolbar-editor.css",
        "features/chat/composer-toolbar-editor.css",
        "text/css; charset=utf-8",
    ),
    (
        "/composer-toolbar-editor.js",
        "features/chat/composer-toolbar-editor.js",
        "text/javascript; charset=utf-8",
    ),
    (
        "/cloud-web.js",
        "hosts/cloud-web.js",
        "text/javascript; charset=utf-8",
    ),
    (
        "/host.js",
        "hosts/environment.js",
        "text/javascript; charset=utf-8",
    ),
    (
        "/device-worker.js",
        "shared/device-proof.js",
        "text/javascript; charset=utf-8",
    ),
    (
        "/layout.js",
        "layouts/viewport.js",
        "text/javascript; charset=utf-8",
    ),
    (
        "/list-sync.js",
        "shared/list-sync.js",
        "text/javascript; charset=utf-8",
    ),
    (
        "/permissions.js",
        "permissions.js",
        "text/javascript; charset=utf-8",
    ),
    (
        "/downloads.js",
        "downloads.js",
        "text/javascript; charset=utf-8",
    ),
    (
        "/downloads.css",
        "downloads.css",
        "text/css; charset=utf-8",
    ),
    (
        "/client-icons/codex.png",
        "client-icons/codex.png",
        "image/png",
    ),
    (
        "/client-icons/claude.png",
        "client-icons/claude.png",
        "image/png",
    ),
    (
        "/client-icons/deepseek.png",
        "client-icons/deepseek.png",
        "image/png",
    ),
    (
        "/client-icons/zcode.png",
        "client-icons/zcode.png",
        "image/png",
    ),
    (
        "/client-icons/antigravity.png",
        "client-icons/antigravity.png",
        "image/png",
    ),
    (
        "/client-lifecycle.css",
        "client-lifecycle.css",
        "text/css; charset=utf-8",
    ),
    (
        "/client-lifecycle.js",
        "client-lifecycle.js",
        "text/javascript; charset=utf-8",
    ),
    (
        "/client-navigation.js",
        "client-navigation.js",
        "text/javascript; charset=utf-8",
    ),
    (
        "/client-navigation.css",
        "client-navigation.css",
        "text/css; charset=utf-8",
    ),
    (
        "/project-picker.js",
        "shared/project-picker.js",
        "text/javascript; charset=utf-8",
    ),
    (
        "/desktop-sessions.js",
        "desktop-sessions.js",
        "text/javascript; charset=utf-8",
    ),
    (
        "/client-accounts.js",
        "client-accounts.js",
        "text/javascript; charset=utf-8",
    ),
    (
        "/cli-access.js",
        "cli-access.js",
        "text/javascript; charset=utf-8",
    ),
    (
        "/wsl-accounts.js",
        "wsl-accounts.js",
        "text/javascript; charset=utf-8",
    ),
    (
        "/desktop-sessions.css",
        "desktop-sessions.css",
        "text/css; charset=utf-8",
    ),
    (
        "/vendor/xterm/xterm.js",
        "vendor/xterm/xterm.js",
        "text/javascript; charset=utf-8",
    ),
    (
        "/vendor/xterm/addon-fit.js",
        "vendor/xterm/addon-fit.js",
        "text/javascript; charset=utf-8",
    ),
    (
        "/vendor/xterm/xterm.css",
        "vendor/xterm/xterm.css",
        "text/css; charset=utf-8",
    ),
    (
        "/command-terminal-panel.js",
        "command-terminal-panel.js",
        "text/javascript; charset=utf-8",
    ),
    (
        "/terminal-panel.js",
        "terminal-panel.js",
        "text/javascript; charset=utf-8",
    ),
    (
        "/floating-panel.js",
        "floating-panel.js",
        "text/javascript; charset=utf-8",
    ),
    (
        "/git-panel.js",
        "git-panel.js",
        "text/javascript; charset=utf-8",
    ),
    (
        "/agents-panel.js",
        "agents-panel.js",
        "text/javascript; charset=utf-8",
    ),
    (
        "/side-chat.js",
        "side-chat.js",
        "text/javascript; charset=utf-8",
    ),
    (
        "/workbench.js",
        "workbench.js",
        "text/javascript; charset=utf-8",
    ),
    (
        "/source-view.js",
        "source-view.js",
        "text/javascript; charset=utf-8",
    ),
    (
        "/code-syntax.js",
        "code-syntax.js",
        "text/javascript; charset=utf-8",
    ),
    (
        "/pdf-preview.js",
        "pdf-preview.js",
        "text/javascript; charset=utf-8",
    ),
    (
        "/html-preview.js",
        "html-preview.js",
        "text/javascript; charset=utf-8",
    ),
    (
        "/vendor/pdfjs/pdf.min.mjs",
        "vendor/pdfjs/pdf.min.mjs",
        "text/javascript; charset=utf-8",
    ),
    (
        "/vendor/pdfjs/pdf.worker.min.mjs",
        "vendor/pdfjs/pdf.worker.min.mjs",
        "text/javascript; charset=utf-8",
    ),
    (
        "/vendor/prism/source-view.min.js",
        "vendor/prism/source-view.min.js",
        "text/javascript; charset=utf-8",
    ),
    (
        "/image-viewer.js",
        "image-viewer.js",
        "text/javascript; charset=utf-8",
    ),
    (
        "/mermaid-renderer.js",
        "mermaid-renderer.js",
        "text/javascript; charset=utf-8",
    ),
    (
        "/mermaid-render-frame.js",
        "mermaid-render-frame.js",
        "text/javascript; charset=utf-8",
    ),
    (
        "/vendor/mermaid/mermaid.min.js",
        "vendor/mermaid/mermaid.min.js",
        "text/javascript; charset=utf-8",
    ),
    (
        "/mermaid-viewer.js",
        "mermaid-viewer.js",
        "text/javascript; charset=utf-8",
    ),
    (
        "/mermaid-viewer.css",
        "mermaid-viewer.css",
        "text/css; charset=utf-8",
    ),
    (
        "/mermaid-cards.js",
        "mermaid-cards.js",
        "text/javascript; charset=utf-8",
    ),
    (
        "/mermaid-cards.css",
        "mermaid-cards.css",
        "text/css; charset=utf-8",
    ),
    (
        "/workbench.css",
        "workbench.css",
        "text/css; charset=utf-8",
    ),
    ("/icon-ui.png", "icon-ui.png", "image/png"),
    ("/icon-favicon.png", "icon-favicon.png", "image/png"),
    ("/icon-touch.png", "icon-touch.png", "image/png"),
    ("/icon-192.png", "icon-192.png", "image/png"),
    ("/icon-dark.png", "icon-dark.png", "image/png"),
    ("/icon-ui-dark.png", "icon-ui-dark.png", "image/png"),
    ("/icon-favicon-dark.png", "icon-favicon-dark.png", "image/png"),
    ("/icon-touch-dark.png", "icon-touch-dark.png", "image/png"),
    ("/icon-192-dark.png", "icon-192-dark.png", "image/png"),
    ("/i18n.js", "i18n.js", "text/javascript; charset=utf-8"),
    ("/app.js", "app.js", "text/javascript; charset=utf-8"),
    (
        "/bootstrap.js",
        "bootstrap.js",
        "text/javascript; charset=utf-8",
    ),
    ("/modes.js", "modes.js", "text/javascript; charset=utf-8"),
    (
        "/attachments.js",
        "attachments.js",
        "text/javascript; charset=utf-8",
    ),
    (
        "/activity.js",
        "activity.js",
        "text/javascript; charset=utf-8",
    ),
    (
        "/fast-mode.js",
        "fast-mode.js",
        "text/javascript; charset=utf-8",
    ),
    (
        "/accounts.js",
        "accounts.js",
        "text/javascript; charset=utf-8",
    ),
    (
        "/account.js",
        "account.js",
        "text/javascript; charset=utf-8",
    ),
    ("/account.css", "account.css", "text/css; charset=utf-8"),
    (
        "/presentation.js",
        "presentation.js",
        "text/javascript; charset=utf-8",
    ),
    (
        "/presentation.css",
        "presentation.css",
        "text/css; charset=utf-8",
    ),
    (
        "/markdown.js",
        "markdown.js",
        "text/javascript; charset=utf-8",
    ),
    (
        "/message-actions.js",
        "message-actions.js",
        "text/javascript; charset=utf-8",
    ),
    (
        "/timeline.js",
        "timeline.js",
        "text/javascript; charset=utf-8",
    ),
    (
        "/vendor/markdown-it.min.js",
        "vendor/markdown-it.min.js",
        "text/javascript; charset=utf-8",
    ),
    (
        "/vendor/texmath.js",
        "vendor/texmath.js",
        "text/javascript; charset=utf-8",
    ),
    (
        "/vendor/katex/katex.min.js",
        "vendor/katex/katex.min.js",
        "text/javascript; charset=utf-8",
    ),
    (
        "/vendor/katex/katex.min.css",
        "vendor/katex/katex.min.css",
        "text/css; charset=utf-8",
    ),
    ("/style.css", "style.css", "text/css; charset=utf-8"),
    (
        "/manifest.webmanifest",
        "manifest.webmanifest",
        "application/manifest+json",
    ),
    (
        "/manifest-dark.webmanifest",
        "manifest-dark.webmanifest",
        "application/manifest+json",
    ),
    ("/icon.png", "icon.png", "image/png"),
];

fn valid_ident_chars(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn match_font_route(public_path: &str) -> Option<&str> {
    let name = public_path.strip_prefix("/vendor/katex/fonts/")?;
    if !name.starts_with("KaTeX_") {
        return None;
    }
    let (stem, ext) = name.rsplit_once('.')?;
    if matches!(ext, "woff2" | "woff" | "ttf") && valid_ident_chars(stem) {
        Some(name)
    } else {
        None
    }
}

fn match_pdf_cmap_route(public_path: &str) -> Option<&str> {
    let name = public_path.strip_prefix("/vendor/pdfjs/cmaps/")?;
    let stem = name.strip_suffix(".bcmap")?;
    valid_ident_chars(stem).then_some(name)
}

fn match_pdf_font_route(public_path: &str) -> Option<&str> {
    let name = public_path.strip_prefix("/vendor/pdfjs/standard_fonts/")?;
    let (stem, ext) = name.rsplit_once('.')?;
    (matches!(ext, "pfb" | "ttf") && valid_ident_chars(stem)).then_some(name)
}

fn validate_relative_posix(relative: &str, url: &str) -> Result<()> {
    ensure!(
        !relative.is_empty() && !relative.starts_with('/') && !relative.contains('\\'),
        "Invalid web asset layout: {url}"
    );
    ensure!(
        Path::new(relative)
            .components()
            .all(|c| matches!(c, Component::Normal(_))),
        "Invalid web asset layout: {url}"
    );
    Ok(())
}

type Layout = BTreeMap<String, Vec<String>>;

fn load_layout(web_dir: &Path) -> Result<Layout> {
    let raw: BTreeMap<String, Value> =
        serde_json::from_slice(&fs::read(web_dir.join("assets.json"))?)
            .context("invalid web/assets.json")?;
    let mut layout = Layout::new();
    for &(url, default_rel, _) in STATIC_ASSETS {
        let sources: Vec<String> = match raw.get(url) {
            Some(Value::String(s)) => vec![s.clone()],
            Some(Value::Array(items)) => {
                ensure!(!items.is_empty(), "Empty web asset layout: {url}");
                let mut list = Vec::with_capacity(items.len());
                for item in items {
                    let s = item
                        .as_str()
                        .with_context(|| format!("Invalid web asset layout: {url}"))?;
                    list.push(s.to_owned());
                }
                list
            }
            Some(_) => bail!("Invalid web asset layout: {url}"),
            None => vec![default_rel.to_owned()],
        };
        for rel in &sources {
            validate_relative_posix(rel, url)?;
        }
        layout.insert(url.to_owned(), sources);
    }
    Ok(layout)
}

fn hex_encode(bytes: impl AsRef<[u8]>) -> String {
    let bytes = bytes.as_ref();
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        use std::fmt::Write;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

struct Builder {
    web_dir: PathBuf,
    web_canon: PathBuf,
    layout: Layout,
    cache: BTreeMap<String, (Vec<u8>, String)>,
}

impl Builder {
    fn new(web_dir: &Path) -> Result<Self> {
        let web_canon = fs::canonicalize(web_dir)?;
        let layout = load_layout(&web_canon)?;
        Ok(Self {
            web_dir: web_dir.to_owned(),
            web_canon,
            layout,
            cache: BTreeMap::new(),
        })
    }

    fn has_public_asset(&self, public_path: &str) -> bool {
        if public_path != "/" && self.layout.contains_key(public_path) {
            return true;
        }
        for (matched, dir) in [
            (match_font_route(public_path), "vendor/katex/fonts"),
            (match_pdf_cmap_route(public_path), "vendor/pdfjs/cmaps"),
            (
                match_pdf_font_route(public_path),
                "vendor/pdfjs/standard_fonts",
            ),
        ] {
            if let Some(file_name) = matched {
                return self.web_dir.join(dir).join(file_name).is_file();
            }
        }
        false
    }

    fn read_source(&self, public_path: &str) -> Result<Vec<u8>> {
        if let Some(sources) = self.layout.get(public_path) {
            let mut out = Vec::new();
            for rel in sources {
                let candidate = self.web_dir.join(rel);
                ensure!(
                    !candidate.is_symlink(),
                    "unexpected web asset symlink: {rel}"
                );
                let resolved = fs::canonicalize(&candidate)
                    .with_context(|| format!("missing web asset: {}", candidate.display()))?;
                ensure!(
                    resolved.starts_with(&self.web_canon),
                    "web asset escapes web root: {rel}"
                );
                out.extend_from_slice(&fs::read(resolved)?);
            }
            return Ok(out);
        }
        for (matched, dir) in [
            (match_font_route(public_path), "vendor/katex/fonts"),
            (match_pdf_cmap_route(public_path), "vendor/pdfjs/cmaps"),
            (
                match_pdf_font_route(public_path),
                "vendor/pdfjs/standard_fonts",
            ),
        ] {
            if let Some(file_name) = matched {
                let candidate = self.web_dir.join(dir).join(file_name);
                if candidate.is_file() && !candidate.is_symlink() {
                    let resolved = fs::canonicalize(&candidate)?;
                    ensure!(
                        resolved.starts_with(&self.web_canon),
                        "vendor asset escapes web root: {public_path}"
                    );
                    return Ok(fs::read(resolved)?);
                }
            }
        }
        bail!("unknown public asset: {public_path}");
    }

    fn rewrite_url(
        &mut self,
        public_path: &str,
        raw_url: &[u8],
        next_seen: &BTreeSet<String>,
    ) -> Result<Vec<u8>> {
        let Ok(value) = std::str::from_utf8(raw_url) else {
            return Ok(raw_url.to_vec());
        };
        if !value.is_ascii() {
            return Ok(raw_url.to_vec());
        }
        let (without_frag, fragment) = match value.split_once('#') {
            Some((before, frag)) => (before, Some(frag)),
            None => (value, None),
        };
        let (parsed_path, query_str) = match without_frag.split_once('?') {
            Some((p, q)) => (p, Some(q)),
            None => (without_frag, None),
        };
        let resolved_path = if parsed_path.starts_with('/') {
            parsed_path.to_owned()
        } else if public_path == "/vendor/katex/katex.min.css" && parsed_path.starts_with("fonts/")
        {
            format!("/vendor/katex/{parsed_path}")
        } else {
            return Ok(raw_url.to_vec());
        };

        if resolved_path == "/"
            || next_seen.contains(&resolved_path)
            || !self.has_public_asset(&resolved_path)
        {
            return Ok(raw_url.to_vec());
        }
        let (_, sub_digest) = self.served(&resolved_path, next_seen)?;
        let mut serializer = form_urlencoded::Serializer::new(String::new());
        if let Some(q) = query_str {
            for (k, v) in form_urlencoded::parse(q.as_bytes()) {
                if k != VERSION_KEY {
                    serializer.append_pair(&k, &v);
                }
            }
        }
        serializer.append_pair(VERSION_KEY, &sub_digest);
        let location = if parsed_path.starts_with('/') {
            resolved_path.as_str()
        } else {
            parsed_path
        };
        let mut updated = format!("{location}?{}", serializer.finish());
        if let Some(frag) = fragment {
            updated.push('#');
            updated.push_str(frag);
        }
        Ok(updated.into_bytes())
    }

    fn served(&mut self, public_path: &str, seen: &BTreeSet<String>) -> Result<(Vec<u8>, String)> {
        if seen.is_empty()
            && let Some(cached) = self.cache.get(public_path)
        {
            return Ok(cached.clone());
        }
        let source = self.read_source(public_path)?;
        if seen.contains(public_path) {
            let digest = hex_encode(Sha256::digest(&source));
            return Ok((source, digest));
        }
        let mut next_seen = seen.clone();
        next_seen.insert(public_path.to_owned());

        let rendered = if public_path == "/" || public_path == "/index.html" {
            self.rewrite_html(&source, public_path, &next_seen)?
        } else if matches!(
            public_path,
            "/manifest.webmanifest" | "/manifest-dark.webmanifest"
        ) {
            self.rewrite_manifest(&source, public_path, &next_seen)?
        } else if public_path.ends_with(".css") {
            self.rewrite_css(&source, public_path, &next_seen)?
        } else if (public_path.ends_with(".js") || public_path.ends_with(".mjs"))
            && !public_path.starts_with("/vendor/")
        {
            self.rewrite_js(&source, public_path, &next_seen)?
        } else {
            source
        };
        let digest = hex_encode(Sha256::digest(&rendered));
        if seen.is_empty() {
            self.cache
                .insert(public_path.to_owned(), (rendered.clone(), digest.clone()));
        }
        Ok((rendered, digest))
    }

    fn rewrite_html(
        &mut self,
        source: &[u8],
        public_path: &str,
        next_seen: &BTreeSet<String>,
    ) -> Result<Vec<u8>> {
        const ATTRS: &[&[u8]] = &[
            b"src",
            b"href",
            b"data-bridge-src",
            b"data-bridge-href",
            b"data-icon-light",
            b"data-icon-dark",
        ];
        let is_word = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
        let mut out = Vec::with_capacity(source.len() + 512);
        let mut i = 0;
        while i < source.len() {
            let mut matched = None;
            if i == 0 || !is_word(source[i - 1]) {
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
                            if j < source.len() && matches!(source[j], b'"' | b'\'') {
                                let quote = source[j];
                                let url_start = j + 1;
                                if url_start < source.len() && source[url_start] == b'/' {
                                    let mut k = url_start + 1;
                                    while k < source.len() && !matches!(source[k], b'"' | b'\'') {
                                        k += 1;
                                    }
                                    if k < source.len() && source[k] == quote && k > url_start {
                                        matched = Some((url_start, k, k + 1));
                                        break;
                                    }
                                }
                            }
                        }
                    }
                }
            }
            if let Some((url_start, url_end, after)) = matched {
                out.extend_from_slice(&source[i..url_start]);
                let replaced =
                    self.rewrite_url(public_path, &source[url_start..url_end], next_seen)?;
                out.extend_from_slice(&replaced);
                out.extend_from_slice(&source[url_end..after]);
                i = after;
            } else {
                out.push(source[i]);
                i += 1;
            }
        }
        Ok(out)
    }

    fn rewrite_manifest(
        &mut self,
        source: &[u8],
        public_path: &str,
        next_seen: &BTreeSet<String>,
    ) -> Result<Vec<u8>> {
        let mut out = Vec::with_capacity(source.len() + 128);
        let mut i = 0;
        while i < source.len() {
            let mut matched = None;
            for key in [b"\"src\"".as_slice(), b"\"href\"".as_slice()] {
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
                        if j + 1 < source.len() && source[j] == b'"' && source[j + 1] == b'/' {
                            let url_start = j + 1;
                            let mut k = url_start + 1;
                            while k < source.len() && source[k] != b'"' && source[k] != b' ' {
                                k += 1;
                            }
                            if k < source.len() && source[k] == b'"' {
                                matched = Some((url_start, k, k + 1));
                                break;
                            }
                        }
                    }
                }
            }
            if let Some((url_start, url_end, after)) = matched {
                out.extend_from_slice(&source[i..url_start]);
                let replaced =
                    self.rewrite_url(public_path, &source[url_start..url_end], next_seen)?;
                out.extend_from_slice(&replaced);
                out.extend_from_slice(&source[url_end..after]);
                i = after;
            } else {
                out.push(source[i]);
                i += 1;
            }
        }
        Ok(out)
    }

    fn rewrite_js(
        &mut self,
        source: &[u8],
        public_path: &str,
        next_seen: &BTreeSet<String>,
    ) -> Result<Vec<u8>> {
        let mut out = Vec::with_capacity(source.len() + 256);
        let mut i = 0;
        while i < source.len() {
            if matches!(source[i], b'"' | b'\'') && i + 1 < source.len() && source[i + 1] == b'/' {
                let quote = source[i];
                let url_start = i + 1;
                let mut k = url_start + 1;
                while k < source.len() && !matches!(source[k], b'"' | b'\'') {
                    k += 1;
                }
                if k < source.len() && source[k] == quote {
                    let candidate = &source[url_start..k];
                    let path_part = match candidate.iter().position(|&b| b == b'?') {
                        Some(q) => &candidate[..q],
                        None => candidate,
                    };
                    let valid_path = path_part.len() > 1
                        && !path_part.iter().any(|b| b.is_ascii_whitespace())
                        && [
                            b".js".as_slice(),
                            b".mjs",
                            b".css",
                            b".png",
                            b".webmanifest",
                        ]
                        .iter()
                        .any(|ext| path_part.ends_with(ext));
                    if valid_path {
                        out.push(quote);
                        let replaced = self.rewrite_url(public_path, candidate, next_seen)?;
                        out.extend_from_slice(&replaced);
                        out.push(quote);
                        i = k + 1;
                        continue;
                    }
                }
            }
            out.push(source[i]);
            i += 1;
        }
        Ok(out)
    }

    fn rewrite_css(
        &mut self,
        source: &[u8],
        public_path: &str,
        next_seen: &BTreeSet<String>,
    ) -> Result<Vec<u8>> {
        let mut out = Vec::with_capacity(source.len() + 256);
        let mut i = 0;
        while i < source.len() {
            if source[i..].starts_with(b"url(") {
                let after_open = i + 4;
                if after_open < source.len() {
                    let (quote, url_start) = if matches!(source[after_open], b'"' | b'\'') {
                        (Some(source[after_open]), after_open + 1)
                    } else {
                        (None, after_open)
                    };
                    let mut k = url_start;
                    while k < source.len() && !matches!(source[k], b')' | b'"' | b'\'') {
                        k += 1;
                    }
                    if k > url_start {
                        let close = match quote {
                            Some(q)
                                if k + 1 < source.len()
                                    && source[k] == q
                                    && source[k + 1] == b')' =>
                            {
                                Some(k + 2)
                            }
                            None if k < source.len() && source[k] == b')' => Some(k + 1),
                            _ => None,
                        };
                        if let Some(next_i) = close {
                            out.extend_from_slice(b"url(");
                            if let Some(q) = quote {
                                out.push(q);
                            }
                            let replaced =
                                self.rewrite_url(public_path, &source[url_start..k], next_seen)?;
                            out.extend_from_slice(&replaced);
                            if let Some(q) = quote {
                                out.push(q);
                            }
                            out.push(b')');
                            i = next_i;
                            continue;
                        }
                    }
                }
            }
            out.push(source[i]);
            i += 1;
        }
        Ok(out)
    }
}

fn inject_host_script(data: &[u8]) -> Result<Vec<u8>> {
    let needle = b"<head>";
    let pos = data
        .windows(needle.len())
        .position(|w| w == needle)
        .context("Expected <head> in chat shell HTML")?;
    let mut out = Vec::with_capacity(data.len() + INJECTED_HOST_SCRIPT.len());
    out.extend_from_slice(&data[..pos]);
    out.extend_from_slice(INJECTED_HOST_SCRIPT);
    out.extend_from_slice(&data[pos + needle.len()..]);
    Ok(out)
}

fn vendor_mime(public_path: &str) -> &'static str {
    if public_path.ends_with(".woff2") {
        "font/woff2"
    } else if public_path.ends_with(".woff") {
        "font/woff"
    } else if public_path.ends_with(".ttf") {
        "font/ttf"
    } else {
        "application/octet-stream"
    }
}

fn assemble_renderers(builder: &mut Builder, out_dir: &Path) -> Result<String> {
    use renderers::*;
    let read = |file: &str| fs::read_to_string(builder.web_dir.join(file));
    let html = read("features/workspace/html-preview-shell.html")?;
    let visualize = assemble_visualize_shell(
        &read("shared/visualize-shell.html")?,
        &read("shared/visualize-runtime.css")?,
        &read("shared/visualize-runtime.js")?,
    );
    let mermaid = read("shared/mermaid-render-shell.html")?;
    let mut versions = BTreeMap::new();
    for path in ["/vendor/mermaid/mermaid.min.js", "/mermaid-render-frame.js"] {
        versions.insert(path, builder.served(path, &BTreeSet::new())?.1);
    }
    let mermaid = assemble_mermaid_shell(&mermaid, |url| versions.get(url).map(String::as_str))
        .map_err(anyhow::Error::msg)?;
    let mut arms = Vec::new();
    for (index, (url, csp, data)) in [
        (HTML_PREVIEW_SHELL_PATH, HTML_PREVIEW_SHELL_CSP.to_owned(), html.into_bytes()),
        (VISUALIZE_SHELL_PATH, VISUALIZE_SHELL_CSP.to_owned(), visualize),
        (MERMAID_SHELL_PATH, mermaid_shell_csp("{origin}"), mermaid),
    ].into_iter().enumerate() {
        let name = format!("cloud-renderer-{index}");
        fs::write(out_dir.join(&name), data)?;
        arms.push(format!(
            "{} => Some(({}, include_bytes!(\"{name}\"))),",
            serde_json::to_string(url)?, serde_json::to_string(&csp)?,
        ));
    }
    Ok(format!(
        "fn renderer(path: &str) -> Option<(&'static str, &'static [u8])>{{match path {{\n{}\n_=>None,}}}}\n",
        arms.join("\n")
    ))
}

fn assemble(web_dir: &Path, out_dir: &Path) -> Result<()> {
    let mut builder = Builder::new(web_dir)?;
    let mut entries: Vec<(String, &'static str)> = STATIC_ASSETS
        .iter()
        .map(|&(url, _, mime)| (url.to_owned(), mime))
        .collect();

    for (dir, matcher) in [
        (
            "vendor/katex/fonts",
            match_font_route as fn(&str) -> Option<&str>,
        ),
        ("vendor/pdfjs/cmaps", match_pdf_cmap_route),
        ("vendor/pdfjs/standard_fonts", match_pdf_font_route),
    ] {
        let folder = web_dir.join(dir);
        if folder.is_dir() {
            let mut names = Vec::new();
            for entry in fs::read_dir(&folder)? {
                let entry = entry?;
                if entry.file_type()?.is_file() {
                    let public_path = format!("/{dir}/{}", entry.file_name().to_string_lossy());
                    if matcher(&public_path).is_some() {
                        names.push(public_path);
                    }
                }
            }
            names.sort();
            for public_path in names {
                let mime = vendor_mime(&public_path);
                entries.push((public_path, mime));
            }
        }
    }

    let empty_seen = BTreeSet::new();
    let mut lines = Vec::with_capacity(entries.len());
    for (index, (url, mime)) in entries.into_iter().enumerate() {
        let (mut data, _) = builder.served(&url, &empty_seen)?;
        if url == "/" || url == "/index.html" {
            data = inject_host_script(&data)?;
        }
        let name = format!("cloud-web-{index}");
        fs::write(out_dir.join(&name), data)?;
        let url_json = serde_json::to_string(&url)?;
        let mime_json = serde_json::to_string(mime)?;
        lines.push(format!(
            "{url_json} => Some(({mime_json}, include_bytes!(\"{name}\"))),"
        ));
    }
    let mut generated = format!(
        "fn asset(path: &str) -> Option<(&'static str, &'static [u8])>{{match path {{\n{}\n_=>None,}}}}\n",
        lines.join("\n")
    );
    generated.push_str(&assemble_renderers(&mut builder, out_dir)?);
    fs::write(out_dir.join("assets.rs"), generated)?;
    Ok(())
}

fn main() {
    println!("cargo:rerun-if-changed=../../../web");
    println!("cargo:rerun-if-changed=../../../rust/web-assets/renderers.rs");
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let web_dir = manifest_dir.join("../../../web");
    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    assemble(&web_dir, &out_dir).expect("could not assemble the workbench");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("android") {
        // Cargokit sets CARGO_ENCODED_RUSTFLAGS, which overrides .cargo/config.toml.
        println!("cargo:rustc-link-arg=-Wl,-z,max-page-size=16384");
    }
}
