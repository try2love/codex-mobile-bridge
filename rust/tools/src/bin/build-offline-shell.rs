//! Package the gateway's public chat shell for the two native offline hosts.
use bridge_tools::web_assets::WebAssets;

use anyhow::{Context, Result, ensure};
use std::{
    collections::{BTreeMap, BTreeSet},
    env, fs,
    path::Path,
};

fn collect_licenses(base: &Path, dir: &Path, destination: &Path) -> Result<()> {
    if !dir.try_exists()? {
        return Ok(());
    }
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        ensure!(
            !ty.is_symlink(),
            "unexpected vendor symlink: {}",
            entry.path().display()
        );
        let path = entry.path();
        if ty.is_dir() {
            collect_licenses(base, &path, destination)?;
        } else if ty.is_file()
            && entry
                .file_name()
                .to_string_lossy()
                .to_ascii_uppercase()
                .contains("LICENSE")
        {
            let rel = path.strip_prefix(base)?;
            let target = destination.join("licenses").join(rel);
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::write(target, fs::read(&path)?)?;
        }
    }
    Ok(())
}

pub fn build(web: &Path, destination: &Path) -> Result<()> {
    let mut builder = WebAssets::new(web)?;
    let paths = builder.all_public_paths()?;

    fs::create_dir_all(destination)?;
    let clients = web.join("features/clients");
    let controls = fs::read_to_string(clients.join("project-order.js"))?;
    let css = fs::read_to_string(clients.join("project-order.css"))?;
    let rules = serde_json::to_string(&css.lines().collect::<Vec<_>>())?;
    // The native hosts inject these controls for older gateways. Keep this
    // script outside the public offline route manifest.
    fs::write(
        destination.join("native-list.js"),
        format!(
            "(()=>{{if(window!==window.top||window.BridgeListControls)return;\n{controls}\nwindow.BridgeListControls={{arrangeChatProjects,desktopProjectKey,rules:{rules}}};}})();\n"
        ),
    )?;
    let mut manifest = BTreeMap::new();
    let empty_seen = BTreeSet::new();
    for path in paths
        .iter()
        .filter(|p| p.as_str() != "/" && p.as_str() != "/index.html")
    {
        let rel = &path[1..];
        let target = destination.join(rel);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        let (bytes, _) = builder.served(path, &empty_seen)?;
        fs::write(&target, bytes)?;
        manifest.insert(path.clone(), rel.to_owned());
    }

    let (page, _) = builder.served("/", &empty_seen)?;
    let needle = b"<html ";
    let mut matches = Vec::new();
    let mut pos = 0;
    while pos + needle.len() <= page.len() {
        if let Some(found) = page[pos..].windows(needle.len()).position(|w| w == needle) {
            let idx = pos + found;
            matches.push(idx);
            pos = idx + needle.len();
        } else {
            break;
        }
    }
    ensure!(
        matches.len() == 1,
        "Expected one root element in the chat shell"
    );
    let idx = matches[0];
    let mut offline_page = Vec::with_capacity(page.len() + 24);
    offline_page.extend_from_slice(&page[..idx]);
    offline_page.extend_from_slice(b"<html data-bridge-offline ");
    offline_page.extend_from_slice(&page[idx + needle.len()..]);
    fs::write(destination.join("index.html"), offline_page)?;

    for entry in ["/", "/index.html", "/offline-reader.html"] {
        manifest.insert(entry.to_owned(), "index.html".to_owned());
    }
    let mut manifest_json = serde_json::to_string(&manifest)?;
    manifest_json.push('\n');
    fs::write(destination.join("manifest.json"), manifest_json)?;

    let vendor = web.join("vendor");
    collect_licenses(&vendor, &vendor, destination)?;
    Ok(())
}

fn main() -> Result<()> {
    let usage = "Usage: build-offline-shell <destination>";
    let mut args = env::args().skip(1);
    let first = args.next().context(usage)?;
    if matches!(first.as_str(), "-h" | "--help") {
        println!("{usage}");
        return Ok(());
    }
    ensure!(args.next().is_none() && !first.starts_with('-'), "{usage}");
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    build(&root.join("web"), Path::new(&first))
}

#[cfg(test)]
mod tests {
    use super::*;
    use bridge_tools::web_assets::STATIC_URLS;
    use serde_json::Value;
    use sha2::{Digest, Sha256};

    #[test]
    fn builds_real_offline_shell_with_versioned_assets_and_licenses() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let tmp_base = root.join(".tmp");
        fs::create_dir_all(&tmp_base)?;
        let temp = tempfile::tempdir_in(&tmp_base)?;
        let dest = temp.path().join("offline-shell");
        build(&root.join("web"), &dest)?;

        let index = fs::read_to_string(dest.join("index.html"))?;
        assert!(index.contains("<html data-bridge-offline "));
        let app_digest = hex::encode(Sha256::digest(fs::read(dest.join("app.js"))?));
        let style_digest = hex::encode(Sha256::digest(fs::read(dest.join("style.css"))?));
        assert!(index.contains(&format!("/app.js?v={app_digest}")));
        assert!(index.contains(&format!("/style.css?v={style_digest}")));

        let manifest: BTreeMap<String, String> =
            serde_json::from_slice(&fs::read(dest.join("manifest.json"))?)?;
        for entry in ["/", "/index.html", "/offline-reader.html"] {
            assert_eq!(manifest.get(entry).map(String::as_str), Some("index.html"));
        }
        assert_eq!(manifest.get("/app.js").map(String::as_str), Some("app.js"));
        assert!(
            manifest
                .keys()
                .any(|k| k.starts_with("/vendor/katex/fonts/KaTeX_"))
        );
        assert!(dest.join("licenses").is_dir());
        Ok(())
    }

    #[test]
    fn unlisted_manifest_entries_and_invalid_root_html_are_rejected() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let tmp_base = root.join(".tmp");
        fs::create_dir_all(&tmp_base)?;
        let temp = tempfile::tempdir_in(&tmp_base)?;
        let web = temp.path().join("web");
        fs::create_dir_all(web.join("vendor/demo"))?;
        let mut assets = BTreeMap::new();
        for &(url, rel) in STATIC_URLS {
            let file = web.join(rel);
            if let Some(parent) = file.parent() {
                fs::create_dir_all(parent)?;
            }
            if url == "/" || url == "/index.html" {
                fs::write(
                    &file,
                    "<html lang=\"zh\"><script src=\"/app.js\"></script><link href=\"/private.css\"></html>",
                )?;
            } else if rel.ends_with(".webmanifest") {
                fs::write(&file, r#"{"icons":[{"src":"/icon.png"}]}"#)?;
            } else {
                fs::write(&file, format!("/* {rel} */"))?;
            }
            assets.insert(url.to_owned(), Value::String(rel.to_owned()));
        }
        fs::write(web.join("private.css"), "secret")?;
        assets.insert("/private.css".into(), Value::String("private.css".into()));
        fs::write(web.join("vendor/demo/LICENSE.txt"), "MIT")?;
        let clients = web.join("features/clients");
        fs::create_dir_all(&clients)?;
        fs::write(clients.join("project-order.js"), "/* fixture */")?;
        fs::write(clients.join("project-order.css"), ".project-move {}")?;
        fs::write(web.join("assets.json"), serde_json::to_vec(&assets)?)?;

        let out = temp.path().join("out");
        build(&web, &out)?;
        assert!(!out.join("private.css").exists());
        let html = fs::read_to_string(out.join("index.html"))?;
        assert!(html.contains("/private.css\""));
        assert!(!html.contains("/private.css?v="));
        assert_eq!(
            fs::read_to_string(out.join("licenses/demo/LICENSE.txt"))?,
            "MIT"
        );

        fs::write(web.join("index.html"), "<html></html>")?;
        assert!(build(&web, &temp.path().join("bad")).is_err());
        Ok(())
    }
}
