//! Zuri's Luau scripts as a WebAssembly module (wasm32-wasip1, a reactor): the guest that
//! zuri-core's `scripting-isolated` runs (docs/dev/scripting.md, "Isolated"). Two exports:
//! `zuri_buffer(n)`, room for a request of `n` bytes, and `zuri_serve()`, which answers it
//! (`zuri_core::script::serve`) and says where the answer is: its address in the high 32
//! bits, its length in the low. Built by scripts/build-luau-guest.sh.
use std::cell::RefCell;

thread_local! {
    static REQUEST: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    static ANSWER: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

#[no_mangle]
pub extern "C" fn zuri_buffer(n: u32) -> *mut u8 {
    REQUEST.with_borrow_mut(|request| {
        request.clear();
        request.resize(n as usize, 0);
        request.as_mut_ptr()
    })
}

#[no_mangle]
pub extern "C" fn zuri_serve() -> u64 {
    let answer = REQUEST.with_borrow(|request| zuri_core::script::serve(request));
    ANSWER.with_borrow_mut(|kept| {
        *kept = answer;
        ((kept.as_ptr() as usize as u64) << 32) | kept.len() as u64
    })
}
