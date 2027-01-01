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

pub fn assemble_mermaid_shell<'a>(
    template: &str,
    version: impl Fn(&str) -> Option<&'a str>,
) -> Result<Vec<u8>, String> {
    let mut body = template.to_owned();
    for (relative, public) in [
        (
            "vendor/mermaid/mermaid.min.js",
            "/vendor/mermaid/mermaid.min.js",
        ),
        ("mermaid-render-frame.js", "/mermaid-render-frame.js"),
    ] {
        let Some(version) = version(public) else {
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
