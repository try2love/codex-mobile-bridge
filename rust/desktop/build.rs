use std::{fs, path::Path};

fn collect(root: &Path, relative: &Path, output: &Path) {
    let source = root.join(relative);
    let target = output.join(relative);
    assert!(!source.symlink_metadata().unwrap().is_symlink());
    if source.is_dir() {
        for child in fs::read_dir(source).unwrap() {
            collect(root, &relative.join(child.unwrap().file_name()), output);
        }
    } else if matches!(
        relative.extension().and_then(|ext| ext.to_str()),
        Some("js" | "css" | "png" | "svg" | "woff2")
    ) {
        fs::create_dir_all(target.parent().unwrap()).unwrap();
        fs::copy(source, target).unwrap();
    }
}

fn main() {
    let root = Path::new("../..");
    let output = Path::new("frontend");
    if output.exists() {
        fs::remove_dir_all(output).expect("clear generated frontend resources");
    }
    fs::create_dir_all(output).expect("create generated frontend directory");
    println!("cargo:rerun-if-changed=../../desktop");
    println!("cargo:rerun-if-changed=../../web");
    println!("cargo:rerun-if-changed=../../package.json");
    println!("cargo:rerun-if-changed=adapter.js");
    let package: serde_json::Value =
        serde_json::from_slice(&fs::read(root.join("package.json")).unwrap()).unwrap();
    let product_version = package["version"]
        .as_str()
        .expect("package.json product version must be a string");
    println!("cargo:rustc-env=BRIDGE_PRODUCT_VERSION={product_version}");
    let identifier = package["build"]["appId"]
        .as_str()
        .expect("missing product identity");
    println!("cargo:rustc-env=BRIDGE_PRODUCT_IDENTIFIER={identifier}");
    for file in package["build"]["files"].as_array().unwrap() {
        let file = file.as_str().unwrap().trim_end_matches("/**");
        if file == "desktop" || file.starts_with("web/") {
            assert!(
                Path::new(file)
                    .components()
                    .all(|part| matches!(part, std::path::Component::Normal(_)))
            );
            collect(root, Path::new(file), output);
        }
    }
    let html = fs::read_to_string(root.join("desktop/index.html"))
        .unwrap()
        .replace(
            "connect-src 'none'",
            "connect-src ipc: http://ipc.localhost",
        )
        .replacen(
            "<script defer",
            "<script src=\"adapter.js\"></script>\n<script defer",
            1,
        );
    fs::write(output.join("desktop/index.html"), html).unwrap();
    fs::copy("adapter.js", output.join("desktop/adapter.js")).unwrap();
    let manifest = tauri_build::AppManifest::new().commands(&[
        "desktop_action",
        "client_install_snapshot",
        "zcode_login_complete",
    ]);
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(manifest)).unwrap();
}
