mod archives;

use serde_json::Value;
use std::{env, fs, path::Path};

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
    let mut files = Vec::with_capacity(FILES.len());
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
            assert_eq!(manifest["engines"]["dsh"], "*");
            assert_eq!(
                manifest["dshBridge"],
                serde_json::json!({"protocol":1,"revision":15})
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
        files.push((name, data));
    }
    archives::write_archives(
        fs::File::create(out.join("plugin.zip"))?,
        fs::File::create(out.join("plugin.tgz"))?,
        &files,
    )?;
    Ok(())
}
