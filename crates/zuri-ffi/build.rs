//! The wasm builds' stack: 256 KB, not Rust's 1 MB. The deepest file Zuri loads (256 levels,
//! counted through nested artboards) plays in 128 KB (measured 2026-12-02 with groups and
//! with Layouts, alone and nested); every player starts 0.75 MB smaller.
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    // (The web's wasm only: Unity's WebGL build (emscripten) and a WASI one were not measured.)
    if std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("wasm32") && std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("unknown") {
        println!("cargo:rustc-link-arg-cdylib=-zstack-size=262144");
    }
}
