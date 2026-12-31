fn main() {
    println!("cargo:rustc-check-cfg=cfg(cmb_tts)");
    println!("cargo:rerun-if-env-changed=CMB_TTS_LIB_DIR");
    if let Ok(libs) = std::env::var("CMB_TTS_LIB_DIR") {
        println!("cargo:rustc-cfg=cmb_tts");
        println!("cargo:rustc-link-search=native={libs}");
        println!("cargo:rerun-if-changed={libs}/libcmb_tts.a");
        println!("cargo:rustc-link-lib=static=cmb_tts");
        if matches!(std::env::var("CARGO_CFG_TARGET_OS").as_deref(), Ok("android" | "macos")) {
            println!("cargo:rustc-link-lib=dylib=sherpa-onnx-c-api");
        } else if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("ios") {
            for lib in ["sherpa-onnx", "onnxruntime"] {
                println!("cargo:rerun-if-changed={libs}/lib{lib}.a");
                println!("cargo:rustc-link-lib=static={lib}");
            }
            println!("cargo:rustc-link-lib=framework=CoreML");
            println!("cargo:rustc-link-lib=framework=Foundation");
            println!("cargo:rustc-link-lib=framework=Accelerate");
            println!("cargo:rustc-link-lib=c++");
        }
    }
    println!("cargo:rerun-if-changed=../../../web");
    for module in ["assets", "html_preview", "mermaid_render", "visualize"] {
        println!("cargo:rerun-if-changed=../../../bridge/api/{module}.py");
    }
    println!("cargo:rerun-if-changed=assets.py");
    let result = std::process::Command::new("python3")
        .args(["-B", "assets.py", &std::env::var("OUT_DIR").unwrap()])
        .status()
        .unwrap();
    assert!(result.success(), "could not assemble the workbench");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("android") {
        // Cargokit sets CARGO_ENCODED_RUSTFLAGS, which overrides .cargo/config.toml.
        println!("cargo:rustc-link-arg=-Wl,-z,max-page-size=16384");
        println!("cargo:rustc-link-arg-cdylib=-Wl,--no-undefined");
    }
}
