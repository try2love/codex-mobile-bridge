use std::{
    env, fs,
    path::{Path, PathBuf},
};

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

#[path = "../tools/windows_helper.rs"]
mod windows_helper;

fn build_claude_helper(root: &Path) {
    let source = root.join("bridge/platforms/windows/claude-helper.cs");
    println!("cargo:rerun-if-changed={}", source.display());
    println!(
        "cargo:rerun-if-changed={}",
        source.with_file_name("executable-identity.cs").display()
    );
    println!("cargo:rerun-if-changed=../tools/windows_helper.rs");
    let output = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("claude-bridge-helper.exe");
    let build = windows_helper::compiler(&source, &output)
        .output()
        .expect("compile Claude helper");
    assert!(
        build.status.success(),
        "Claude helper compilation failed: {}{}",
        String::from_utf8_lossy(&build.stdout),
        String::from_utf8_lossy(&build.stderr)
    );
    let result = std::process::Command::new(output)
        .arg("--self-check")
        .output()
        .expect("check Claude helper");
    assert!(result.status.success(), "Claude helper self-check failed");
}

fn main() {
    let root = Path::new("../..");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
        && env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("x86_64")
    {
        build_claude_helper(root);
    }
    // Separate Cargo target directories do not share a build lock. Keep the
    // assets alive in this build's OUT_DIR until generate_context! reads them.
    let frontend = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("frontend");
    let output = frontend.as_path();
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
    let mut config: serde_json::Value = match env::var_os("TAURI_CONFIG") {
        Some(value) => serde_json::from_str(value.to_str().expect("TAURI_CONFIG must be UTF-8"))
            .expect("invalid TAURI_CONFIG"),
        None => serde_json::json!({}),
    };
    // Tauri tries Url before Directory. A drive letter is a valid URL scheme,
    // so use the canonical verbatim Windows path even for short target paths.
    let assets = output.canonicalize().expect("resolve generated frontend");
    config["build"]["frontendDist"] = serde_json::json!(assets);
    println!("cargo:rustc-env=TAURI_CONFIG={config}");
    let manifest = tauri_build::AppManifest::new().commands(&[
        "desktop_action",
        "client_install_snapshot",
        "zcode_login_complete",
    ]);
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(manifest)).unwrap();
}
