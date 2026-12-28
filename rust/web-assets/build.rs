use serde_json::Value;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

fn validate_relative_path(url: &str, relative: &str) {
    if relative.is_empty()
        || relative.starts_with('/')
        || relative.contains('\\')
        || relative
            .split('/')
            .any(|part| part.is_empty() || part == "." || part == "..")
    {
        panic!("invalid web asset layout for {url}: {relative}");
    }
}

fn is_safe_ident(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
}

fn is_katex_font_name(name: &str) -> bool {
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

fn is_safe_stem_ext(name: &str, extensions: &[&str]) -> bool {
    for &ext in extensions {
        if let Some(stem) = name.strip_suffix(ext) {
            return is_safe_ident(stem);
        }
    }
    false
}

fn mime_for_url(url: &str) -> &'static str {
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

fn main() {
    let web = Path::new("../../web").canonicalize().unwrap();
    let out = PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    println!("cargo:rerun-if-changed=../../web");
    println!("cargo:rerun-if-changed=../web-assets/public.txt");

    let mapping: BTreeMap<String, Value> =
        serde_json::from_slice(&fs::read(web.join("assets.json")).unwrap()).unwrap();
    let mut routes: BTreeMap<String, (Vec<u8>, &'static str)> = BTreeMap::new();

    for url in include_str!("public.txt").lines() {
        if url.is_empty() {
            continue;
        }
        let default_rel = if url == "/" {
            "index.html"
        } else {
            url.trim_start_matches('/')
        };
        let paths: Vec<&str> = match mapping.get(url) {
            Some(Value::Array(list)) => {
                assert!(!list.is_empty(), "empty web asset layout: {url}");
                list.iter()
                    .map(|item| {
                        item.as_str()
                            .unwrap_or_else(|| panic!("invalid web asset layout: {url}"))
                    })
                    .collect()
            }
            Some(Value::String(item)) => vec![item.as_str()],
            None => vec![default_rel],
            _ => panic!("unsupported asset layout: {url}"),
        };
        let mut bytes = Vec::new();
        for path in paths {
            validate_relative_path(url, path);
            let source = web
                .join(path)
                .canonicalize()
                .unwrap_or_else(|_| panic!("missing {path} for {url}"));
            assert!(source.starts_with(&web), "asset outside web root: {path}");
            assert!(source.is_file(), "asset is not a file: {path}");
            bytes.extend(fs::read(source).unwrap());
        }
        assert!(
            routes
                .insert(url.to_string(), (bytes, mime_for_url(url)))
                .is_none(),
            "duplicate public route: {url}"
        );
    }

    let mut katex_fonts: Vec<_> = fs::read_dir(web.join("vendor/katex/fonts"))
        .unwrap()
        .map(|entry| entry.unwrap())
        .collect();
    katex_fonts.sort_by_key(|entry| entry.file_name());
    for item in katex_fonts {
        if item.file_type().unwrap().is_file()
            && let Some(name) = item.file_name().to_str()
            && is_katex_font_name(name)
        {
            let url = format!("/vendor/katex/fonts/{name}");
            let mime = mime_for_url(&url);
            routes.insert(url, (fs::read(item.path()).unwrap(), mime));
        }
    }

    let mut pdf_cmaps: Vec<_> = fs::read_dir(web.join("vendor/pdfjs/cmaps"))
        .unwrap()
        .map(|entry| entry.unwrap())
        .collect();
    pdf_cmaps.sort_by_key(|entry| entry.file_name());
    for item in pdf_cmaps {
        if item.file_type().unwrap().is_file()
            && let Some(name) = item.file_name().to_str()
            && is_safe_stem_ext(name, &[".bcmap"])
        {
            let url = format!("/vendor/pdfjs/cmaps/{name}");
            let mime = mime_for_url(&url);
            routes.insert(url, (fs::read(item.path()).unwrap(), mime));
        }
    }

    let mut pdf_fonts: Vec<_> = fs::read_dir(web.join("vendor/pdfjs/standard_fonts"))
        .unwrap()
        .map(|entry| entry.unwrap())
        .collect();
    pdf_fonts.sort_by_key(|entry| entry.file_name());
    for item in pdf_fonts {
        if item.file_type().unwrap().is_file()
            && let Some(name) = item.file_name().to_str()
            && is_safe_stem_ext(name, &[".pfb", ".ttf"])
        {
            let url = format!("/vendor/pdfjs/standard_fonts/{name}");
            let mime = mime_for_url(&url);
            routes.insert(url, (fs::read(item.path()).unwrap(), mime));
        }
    }

    for (out_name, rel_path) in [
        ("visualize-shell.html", "shared/visualize-shell.html"),
        ("visualize-runtime.css", "shared/visualize-runtime.css"),
        ("visualize-runtime.js", "shared/visualize-runtime.js"),
        (
            "mermaid-render-shell.html",
            "shared/mermaid-render-shell.html",
        ),
        (
            "html-preview-shell.html",
            "features/workspace/html-preview-shell.html",
        ),
    ] {
        let source = web
            .join(rel_path)
            .canonicalize()
            .unwrap_or_else(|_| panic!("missing {rel_path}"));
        assert!(source.starts_with(&web));
        assert!(source.is_file());
        fs::write(out.join(out_name), fs::read(source).unwrap()).unwrap();
    }

    let mut source = String::from("&[\n");
    for (index, (url, (bytes, mime))) in routes.into_iter().enumerate() {
        fs::write(out.join(format!("asset-{index}")), bytes).unwrap();
        source.push_str(&format!(
            "    ({url:?}, {mime:?}, include_bytes!(concat!(env!(\"OUT_DIR\"), \"/asset-{index}\"))),\n"
        ));
    }
    source.push_str("]\n");
    fs::write(out.join("routes.rs"), source).unwrap();
}
