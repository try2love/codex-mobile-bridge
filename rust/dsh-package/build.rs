use flate2::{Compression, write::GzEncoder};
use serde_json::Value;
use std::{env, fs, io::Write, path::Path};
use zip::{ZipWriter, write::SimpleFileOptions};

// Only the distributable sources. Never walk a user's installed plugin directory.
const FILES: [(&str, &str); 8] = [
    (
        "package.json",
        "bridge/clients/deepseek/plugin/package.json",
    ),
    (
        "cordis.patch.yml",
        "bridge/clients/deepseek/plugin/cordis.patch.yml",
    ),
    ("index.mjs", "bridge/clients/deepseek/plugin/index.mjs"),
    ("README.md", "bridge/clients/deepseek/plugin/README.md"),
    ("host.mjs", "bridge/clients/deepseek/host.mjs"),
    ("LICENSE", "LICENSE"),
    ("NOTICE", "NOTICE"),
    (
        "LICENSE.coding-mobile",
        "bridge/clients/LICENSE.coding-mobile",
    ),
];

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let root = Path::new("../..").canonicalize()?;
    let out = env::var_os("OUT_DIR").unwrap();
    let out = Path::new(&out);
    let mut zip = ZipWriter::new(fs::File::create(out.join("plugin.zip"))?);
    let options = SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .unix_permissions(0o644);
    let gzip = GzEncoder::new(
        fs::File::create(out.join("plugin.tgz"))?,
        Compression::default(),
    );
    let mut tar = tar::Builder::new(gzip);
    for (name, relative) in FILES {
        println!("cargo:rerun-if-changed=../../{relative}");
        let path = root.join(relative);
        assert!(
            path.symlink_metadata()?.is_file() && path.canonicalize()? == path,
            "invalid plugin source: {name}"
        );
        let data = fs::read(path)?;
        if name == "package.json" {
            let manifest: Value = serde_json::from_slice(&data)?;
            assert_eq!(manifest["name"], "dsh-codex-mobile-bridge");
            assert_eq!(manifest["engines"]["dsh"], "0.4.0-rc.1");
            println!(
                "cargo:rustc-env=DSH_CORE_VERSION={}",
                manifest["engines"]["dsh"].as_str().unwrap()
            );
            assert_eq!(
                manifest["dshBridge"],
                serde_json::json!({"protocol":1,"revision":13})
            );
            assert!(
                manifest.get("scripts").is_none(),
                "development scripts cannot ship in the plugin"
            );
            let version = manifest["version"]
                .as_str()
                .expect("missing plugin version");
            assert!(
                !version.is_empty()
                    && version
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b".-+".contains(&b))
            );
            println!("cargo:rustc-env=DSH_PLUGIN_VERSION={version}");
        }
        zip.start_file(format!("dsh-codex-mobile-bridge/{name}"), options)?;
        zip.write_all(&data)?;
        let mut header = tar::Header::new_ustar();
        header.set_mode(0o644);
        header.set_size(data.len() as u64);
        tar.append_data(&mut header, format!("package/{name}"), &data[..])?;
    }
    zip.finish()?;
    tar.into_inner()?.finish()?;
    Ok(())
}
