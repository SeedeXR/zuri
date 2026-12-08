//! `cfg(scripts)` where a build runs scripts, natively or in a guest (`cfg(guest)`: isolated, or
//! the host's); and with
//! `scripting-isolated`, the Luau guest precompiled for Pulley (docs/dev/scripting.md, "Isolated").
fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rustc-check-cfg=cfg(scripts)");
    println!("cargo::rustc-check-cfg=cfg(guest)");
    let on = |feature: &str| std::env::var_os(feature).is_some();
    if ["CARGO_FEATURE_SCRIPTING", "CARGO_FEATURE_SCRIPTING_ISOLATED", "CARGO_FEATURE_SCRIPTING_HOSTED"].iter().any(|f| on(f)) {
        println!("cargo::rustc-cfg=scripts");
    }
    // (`guest`: the scripts run in a guest, wasmtime's or the host's.)
    if on("CARGO_FEATURE_SCRIPTING_ISOLATED") || on("CARGO_FEATURE_SCRIPTING_HOSTED") {
        println!("cargo::rustc-cfg=guest");
    }
    #[cfg(feature = "scripting-isolated")]
    isolated();
}

#[cfg(feature = "scripting-isolated")]
include!("src/script/config.rs");

/// The guest, for the pointer width of the target (Pulley's code is the same on every host
/// of that width).
#[cfg(feature = "scripting-isolated")]
fn isolated() {
    println!("cargo::rerun-if-changed=luau-guest.wasm");
    println!("cargo::rerun-if-changed=src/script/config.rs");
    let pulley = if std::env::var("CARGO_CFG_TARGET_POINTER_WIDTH").as_deref() == Ok("32") { "pulley32" } else { "pulley64" };
    let engine = wasmtime::Engine::new(&config(pulley)).expect("the guest's engine");
    let wasm = std::fs::read("luau-guest.wasm").expect("luau-guest.wasm (scripts/build-luau-guest.sh)");
    let code = engine.precompile_module(&wasm).expect("the Luau guest precompiles");
    let out = std::path::Path::new(&std::env::var_os("OUT_DIR").expect("cargo sets OUT_DIR")).join("luau-guest.cwasm");
    std::fs::write(out, code).expect("OUT_DIR is writable");
}
