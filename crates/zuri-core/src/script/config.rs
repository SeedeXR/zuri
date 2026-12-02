/// The engine's settings for the Luau guest: the same where it is precompiled (build.rs) and
/// where it runs, since a precompiled module loads only into an engine of the same settings.
/// Pulley, wasmtime's interpreter, for every host (no JIT: a console's or a phone's rules
/// allow it); wasm exceptions, which Luau's errors are; and a deadline by epochs.
fn config(pulley: &str) -> wasmtime::Config {
    let mut config = wasmtime::Config::new();
    config.target(pulley).expect("wasmtime is built with Pulley");
    config.wasm_exceptions(true).epoch_interruption(true);
    config
}
