//! Shared production web asset loader and URL versioning for `bridge-tools`.
use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Component, Path, PathBuf},
};
use url::form_urlencoded;

pub const VERSION_KEY: &str = "v";

pub const STATIC_URLS: &[(&str, &str)] = &[
    ("/", "index.html"),
    ("/index.html", "index.html"),
    ("/file-actions.js", "file-actions.js"),
    (
        "/composer-toolbar-editor.css",
        "features/chat/composer-toolbar-editor.css",
    ),
    (
        "/composer-toolbar-editor.js",
        "features/chat/composer-toolbar-editor.js",
    ),
    ("/cloud-web.js", "hosts/cloud-web.js"),
    ("/host.js", "hosts/environment.js"),
    ("/device-worker.js", "shared/device-proof.js"),
    ("/layout.js", "layouts/viewport.js"),
    ("/list-sync.js", "shared/list-sync.js"),
    ("/permissions.js", "permissions.js"),
    ("/downloads.js", "downloads.js"),
    ("/downloads.css", "downloads.css"),
    ("/client-icons/codex.png", "client-icons/codex.png"),
    ("/client-icons/claude.png", "client-icons/claude.png"),
    ("/client-icons/deepseek.png", "client-icons/deepseek.png"),
    ("/client-icons/zcode.png", "client-icons/zcode.png"),
    (
        "/client-icons/antigravity.png",
        "client-icons/antigravity.png",
    ),
    ("/client-lifecycle.css", "client-lifecycle.css"),
    ("/client-lifecycle.js", "client-lifecycle.js"),
    ("/client-navigation.js", "client-navigation.js"),
    ("/client-navigation.css", "client-navigation.css"),
    ("/project-picker.js", "shared/project-picker.js"),
    ("/desktop-sessions.js", "desktop-sessions.js"),
    ("/client-accounts.js", "client-accounts.js"),
    ("/cli-access.js", "cli-access.js"),
    ("/wsl-accounts.js", "wsl-accounts.js"),
    ("/desktop-sessions.css", "desktop-sessions.css"),
    ("/vendor/xterm/xterm.js", "vendor/xterm/xterm.js"),
    ("/vendor/xterm/addon-fit.js", "vendor/xterm/addon-fit.js"),
    ("/vendor/xterm/xterm.css", "vendor/xterm/xterm.css"),
    ("/command-terminal-panel.js", "command-terminal-panel.js"),
    ("/terminal-panel.js", "terminal-panel.js"),
    ("/floating-panel.js", "floating-panel.js"),
    ("/git-panel.js", "git-panel.js"),
    ("/agents-panel.js", "agents-panel.js"),
    ("/side-chat.js", "side-chat.js"),
    ("/workbench.js", "workbench.js"),
    ("/source-view.js", "source-view.js"),
    ("/code-syntax.js", "code-syntax.js"),
    ("/pdf-preview.js", "pdf-preview.js"),
    ("/html-preview.js", "html-preview.js"),
    ("/vendor/pdfjs/pdf.min.mjs", "vendor/pdfjs/pdf.min.mjs"),
    (
        "/vendor/pdfjs/pdf.worker.min.mjs",
        "vendor/pdfjs/pdf.worker.min.mjs",
    ),
    (
        "/vendor/prism/source-view.min.js",
        "vendor/prism/source-view.min.js",
    ),
    ("/image-viewer.js", "image-viewer.js"),
    ("/mermaid-renderer.js", "mermaid-renderer.js"),
    ("/mermaid-render-frame.js", "mermaid-render-frame.js"),
    (
        "/vendor/mermaid/mermaid.min.js",
        "vendor/mermaid/mermaid.min.js",
    ),
    ("/mermaid-viewer.js", "mermaid-viewer.js"),
    ("/mermaid-viewer.css", "mermaid-viewer.css"),
    ("/mermaid-cards.js", "mermaid-cards.js"),
    ("/mermaid-cards.css", "mermaid-cards.css"),
    ("/workbench.css", "workbench.css"),
    ("/icon-ui.png", "icon-ui.png"),
    ("/icon-favicon.png", "icon-favicon.png"),
    ("/icon-touch.png", "icon-touch.png"),
    ("/icon-192.png", "icon-192.png"),
    ("/icon-dark.png", "icon-dark.png"),
    ("/icon-ui-dark.png", "icon-ui-dark.png"),
    ("/icon-favicon-dark.png", "icon-favicon-dark.png"),
    ("/icon-touch-dark.png", "icon-touch-dark.png"),
    ("/icon-192-dark.png", "icon-192-dark.png"),
    ("/i18n.js", "i18n.js"),
    ("/app.js", "app.js"),
    ("/bootstrap.js", "bootstrap.js"),
    ("/modes.js", "modes.js"),
    ("/attachments.js", "attachments.js"),
    ("/activity.js", "activity.js"),
    ("/fast-mode.js", "fast-mode.js"),
    ("/accounts.js", "accounts.js"),
    ("/account.js", "account.js"),
    ("/account.css", "account.css"),
    ("/presentation.js", "presentation.js"),
    ("/presentation.css", "presentation.css"),
    ("/markdown.js", "markdown.js"),
    ("/message-actions.js", "message-actions.js"),
    ("/timeline.js", "timeline.js"),
    ("/vendor/markdown-it.min.js", "vendor/markdown-it.min.js"),
    ("/vendor/texmath.js", "vendor/texmath.js"),
    ("/vendor/katex/katex.min.js", "vendor/katex/katex.min.js"),
    ("/vendor/katex/katex.min.css", "vendor/katex/katex.min.css"),
    ("/style.css", "style.css"),
    ("/manifest.webmanifest", "manifest.webmanifest"),
    ("/manifest-dark.webmanifest", "manifest-dark.webmanifest"),
    ("/icon.png", "icon.png"),
];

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

pub const HTML_PREVIEW_SHELL_PATH: &str = "/html-preview-shell";
pub const HTML_PREVIEW_SHELL_CSP: &str = concat!(
    "sandbox allow-scripts; default-src 'none'; script-src 'unsafe-inline'; ",
    "style-src 'unsafe-inline'; img-src data:; font-src data:; media-src data:; ",
    "connect-src 'none'; frame-src 'none'; object-src 'none'; worker-src 'none'; ",
    "base-uri 'none'; form-action 'none'; frame-ancestors 'self'"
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

fn valid_ident_chars(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

pub fn match_font_route(public_path: &str) -> Option<&str> {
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

pub fn match_pdf_cmap_route(public_path: &str) -> Option<&str> {
    let name = public_path.strip_prefix("/vendor/pdfjs/cmaps/")?;
    let stem = name.strip_suffix(".bcmap")?;
    valid_ident_chars(stem).then_some(name)
}

pub fn match_pdf_font_route(public_path: &str) -> Option<&str> {
    let name = public_path.strip_prefix("/vendor/pdfjs/standard_fonts/")?;
    let (stem, ext) = name.rsplit_once('.')?;
    (matches!(ext, "pfb" | "ttf") && valid_ident_chars(stem)).then_some(name)
}

pub fn content_type_for(public_path: &str) -> &'static str {
    if public_path == "/" || public_path == "/index.html" {
        return "text/html; charset=utf-8";
    }
    if let Some(name) = match_font_route(public_path) {
        return match name.rsplit_once('.').map(|(_, ext)| ext) {
            Some("woff2") => "font/woff2",
            Some("woff") => "font/woff",
            Some("ttf") => "font/ttf",
            _ => "application/octet-stream",
        };
    }
    if match_pdf_cmap_route(public_path).is_some() {
        return "application/octet-stream";
    }
    if let Some(name) = match_pdf_font_route(public_path) {
        return if name.ends_with(".ttf") {
            "font/ttf"
        } else {
            "application/octet-stream"
        };
    }
    match public_path.rsplit_once('.').map(|(_, ext)| ext) {
        Some("js" | "mjs") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("png") => "image/png",
        Some("webmanifest") => "application/manifest+json",
        Some("html") => "text/html; charset=utf-8",
        _ => "application/octet-stream",
    }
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

pub type Layout = BTreeMap<String, Vec<String>>;

pub fn load_layout(web_dir: &Path) -> Result<Layout> {
    let raw: BTreeMap<String, Value> =
        serde_json::from_slice(&fs::read(web_dir.join("assets.json"))?)
            .context("invalid web/assets.json")?;
    let mut layout = Layout::new();
    for &(url, default_rel) in STATIC_URLS {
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

#[derive(Clone, Debug)]
pub struct ServedAsset {
    pub bytes: Vec<u8>,
    pub digest: String,
    pub content_type: &'static str,
}

pub struct WebAssets {
    web_dir: PathBuf,
    web_canon: PathBuf,
    pub layout: Layout,
    cache: BTreeMap<String, (Vec<u8>, String)>,
}

impl WebAssets {
    pub fn new(web_dir: &Path) -> Result<Self> {
        let web_canon = fs::canonicalize(web_dir)?;
        let layout = load_layout(&web_canon)?;
        Ok(Self {
            web_dir: web_dir.to_owned(),
            web_canon,
            layout,
            cache: BTreeMap::new(),
        })
    }

    pub fn web_dir(&self) -> &Path {
        &self.web_dir
    }

    pub fn has_static_url(&self, public_path: &str) -> bool {
        self.layout.contains_key(public_path)
    }

    pub fn has_public_asset(&self, public_path: &str) -> bool {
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

    pub fn is_servable_route(&self, public_path: &str) -> bool {
        public_path == "/" || self.has_public_asset(public_path)
    }

    pub fn all_public_paths(&self) -> Result<BTreeSet<String>> {
        let mut paths: BTreeSet<String> = self.layout.keys().cloned().collect();
        for (dir, matcher) in [
            (
                "vendor/katex/fonts",
                match_font_route as fn(&str) -> Option<&str>,
            ),
            ("vendor/pdfjs/cmaps", match_pdf_cmap_route),
            ("vendor/pdfjs/standard_fonts", match_pdf_font_route),
        ] {
            let folder = self.web_dir.join(dir);
            if folder.is_dir() {
                for entry in fs::read_dir(&folder)? {
                    let entry = entry?;
                    if entry.file_type()?.is_file() {
                        let name = format!("/{dir}/{}", entry.file_name().to_string_lossy());
                        if matcher(&name).is_some() {
                            paths.insert(name);
                        }
                    }
                }
            }
        }
        Ok(paths)
    }

    pub fn read_checked_relative(&self, rel: &str) -> Result<Vec<u8>> {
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
        Ok(fs::read(resolved)?)
    }

    fn read_source(&self, public_path: &str) -> Result<Vec<u8>> {
        if let Some(sources) = self.layout.get(public_path) {
            let mut out = Vec::new();
            for rel in sources {
                out.extend_from_slice(&self.read_checked_relative(rel)?);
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

    pub fn served_asset(&mut self, public_path: &str) -> Result<ServedAsset> {
        let empty = BTreeSet::new();
        let (bytes, digest) = self.served(public_path, &empty)?;
        Ok(ServedAsset {
            bytes,
            digest,
            content_type: content_type_for(public_path),
        })
    }

    pub fn current_version(&mut self, public_path: &str) -> Result<String> {
        let empty = BTreeSet::new();
        let (_, digest) = self.served(public_path, &empty)?;
        Ok(digest)
    }

    pub fn visualize_shell_bytes(&self) -> Result<Vec<u8>> {
        let mut source =
            String::from_utf8(self.read_checked_relative("shared/visualize-shell.html")?)
                .context("visualize-shell.html must be UTF-8")?;
        for (key, filename) in [
            ("STYLE", "shared/visualize-runtime.css"),
            ("RUNTIME", "shared/visualize-runtime.js"),
        ] {
            let content = String::from_utf8(self.read_checked_relative(filename)?)
                .with_context(|| format!("{filename} must be UTF-8"))?;
            let encoded = serde_json::to_string(&content)?.replace('<', "\\u003c");
            source = source.replace(&format!("__{key}__"), &encoded);
        }
        Ok(source.into_bytes())
    }

    pub fn html_preview_shell_bytes(&self) -> Result<Vec<u8>> {
        self.read_checked_relative("features/workspace/html-preview-shell.html")
    }

    pub fn mermaid_shell_bytes(&mut self) -> Result<Vec<u8>> {
        let mut body =
            String::from_utf8(self.read_checked_relative("shared/mermaid-render-shell.html")?)
                .context("mermaid-render-shell.html must be UTF-8")?;
        for (relative, public) in [
            (
                "vendor/mermaid/mermaid.min.js",
                "/vendor/mermaid/mermaid.min.js",
            ),
            ("mermaid-render-frame.js", "/mermaid-render-frame.js"),
        ] {
            let old = format!("src=\"{relative}\"");
            ensure!(
                body.matches(&old).count() == 1,
                "Missing fixed Mermaid shell script: {public}"
            );
            let version = self.current_version(public)?;
            let new = format!("src=\"{relative}?v={version}\"");
            body = body.replacen(&old, &new, 1);
        }
        Ok(body.into_bytes())
    }

    pub fn served(
        &mut self,
        public_path: &str,
        seen: &BTreeSet<String>,
    ) -> Result<(Vec<u8>, String)> {
        if seen.is_empty()
            && let Some(cached) = self.cache.get(public_path)
        {
            return Ok(cached.clone());
        }
        let source = self.read_source(public_path)?;
        if seen.contains(public_path) {
            let digest = hex::encode(Sha256::digest(&source));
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
        let digest = hex::encode(Sha256::digest(&rendered));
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loads_production_web_assets_and_versions_nested_references() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let mut assets = WebAssets::new(&root.join("web"))?;
        let index = assets.served_asset("/")?;
        let app = assets.served_asset("/app.js")?;
        let style = assets.served_asset("/style.css")?;
        let html = String::from_utf8(index.bytes)?;
        assert!(html.contains(&format!("/app.js?v={}", app.digest)));
        assert!(html.contains(&format!("/style.css?v={}", style.digest)));
        assert_eq!(index.content_type, "text/html; charset=utf-8");
        assert_eq!(app.content_type, "text/javascript; charset=utf-8");
        assert_eq!(style.content_type, "text/css; charset=utf-8");

        let viz = String::from_utf8(assets.visualize_shell_bytes()?)?;
        assert!(!viz.contains("__STYLE__"));
        assert!(!viz.contains("__RUNTIME__"));
        let mermaid = String::from_utf8(assets.mermaid_shell_bytes()?)?;
        assert!(mermaid.contains("mermaid-render-frame.js?v="));
        Ok(())
    }
}
