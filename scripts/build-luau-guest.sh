#!/usr/bin/env bash
# Builds crates/zuri-core/luau-guest.wasm: Zuri's Luau scripts as a WebAssembly module, the
# guest zuri-core's `scripting-isolated` runs (docs/dev/scripting.md, "Isolated").
#
#   bash scripts/build-luau-guest.sh            # build it (the SDK is fetched once)
#   bash scripts/build-luau-guest.sh --check    # and fail if it differs from the committed one
#
# The committed one is built on an Apple-silicon Mac (and checked there by CI): the SDK's
# prebuilt libc++abi keeps two of its own source paths, which differ from one host's SDK to
# another's, so another host builds the same code in bytes that differ there.
# Luau is C++ with exceptions, so the module is built with wasi-sdk's libc++ for wasm
# exceptions, pinned here by version and checksum (WASI_SDK=<dir> uses one already there).
# A reactor (crt1-reactor.o): its `_initialize` runs the constructors once, and the host's
# calls after it do not run them again.
set -euo pipefail
cd "$(dirname "$0")/.."
VERSION=34.0
case "$(uname -s)-$(uname -m)" in
    Darwin-arm64) HOST=arm64-macos SUM=9c59398106b417f8f14913380fdf0097a8cc0ff4af9eb3ce0065a859e88d49e9 ;;
    Darwin-x86_64) HOST=x86_64-macos SUM=87d27fa8adc68dee59bfbf2e22a6d34ef717c34d6bf1d8af2a56fc929d9ce0eb ;;
    Linux-aarch64) HOST=arm64-linux SUM=f7e243dff54d60bcc576e94d6166b69f410f2500ae4a9ceef34315be10e77971 ;;
    Linux-x86_64) HOST=x86_64-linux SUM=b761e3a0721dbae9c09a0059e5fdb2bf917d1b4a8a7b430fb3b5aafb0984b2c4 ;;
    MINGW*-x86_64 | MSYS*-x86_64) HOST=x86_64-windows SUM=cccb5c323a9b34f0349a9b09e8804a0a7632c68c3310f4b5f437ed57d7e71d8f ;;
    *) echo "error: no wasi-sdk $VERSION for $(uname -s)-$(uname -m); set WASI_SDK" >&2; exit 1 ;;
esac
SDK="${WASI_SDK:-target/wasi-sdk-$VERSION-$HOST}"
if [ ! -x "$SDK/bin/clang" ] && [ ! -x "$SDK/bin/clang.exe" ]; then
    tarball="target/wasi-sdk-$VERSION-$HOST.tar.gz"
    curl -fsSL -o "$tarball" "https://github.com/WebAssembly/wasi-sdk/releases/download/wasi-sdk-${VERSION%%.*}/wasi-sdk-$VERSION-$HOST.tar.gz"
    got="$( (sha256sum "$tarball" 2>/dev/null || shasum -a 256 "$tarball") | cut -d' ' -f1)"
    [ "$got" = "$SUM" ] || { rm -f "$tarball"; echo "error: wasi-sdk's checksum is $got, not $SUM" >&2; exit 1; }
    mkdir -p "$SDK" && tar -xzf "$tarball" -C "$SDK" --strip-components=1 && rm "$tarball"
fi
SDK="$(cd "$SDK" && pwd)" SYS="$SDK/share/wasi-sysroot"
export CC_wasm32_wasip1="$SDK/bin/clang" CXX_wasm32_wasip1="$SDK/bin/clang++" AR_wasm32_wasip1="$SDK/bin/llvm-ar" CXXSTDLIB_wasm32_wasip1=c++
export CFLAGS_wasm32_wasip1="--sysroot=$SYS -D_WASI_EMULATED_PROCESS_CLOCKS"
export CXXFLAGS_wasm32_wasip1="$CFLAGS_wasm32_wasip1 -fwasm-exceptions -mllvm -wasm-use-legacy-eh=false -include stdlib.h -isystem $SYS/include/wasm32-wasip1/eh/c++/v1"
# (As `--config`, after cargo-ship's own: cargo joins the two lists, so its path remap stays.)
flags="'-Ctarget-feature=+exception-handling', '-Cllvm-args=-wasm-use-legacy-eh=false', '-L$SYS/lib/wasm32-wasip1/eh', '-L$SYS/lib/wasm32-wasip1', '-lstatic=c++abi', '-lstatic=unwind', '-lstatic=wasi-emulated-process-clocks', '-Clink-arg=$SYS/lib/wasm32-wasip1/crt1-reactor.o', '-Clink-arg=--export=_initialize'"
# Rust's own library is built again here, with unwinding (the one rustup gives for wasm
# aborts on it): a script's error raised in a Rust callback (the time limit's, say) is a C++
# exception, and it must pass through Rust's frames to Luau's `pcall`, not abort the guest.
# (`-Zbuild-std` is unstable; RUSTC_BOOTSTRAP lets this one build use it on stable Rust.)
rustup target add wasm32-wasip1 >/dev/null 2>&1 || true
rustup component add rust-src >/dev/null 2>&1 || true
RUSTC_BOOTSTRAP=1 bash scripts/cargo-ship.sh --config "build.rustflags=[$flags, '-Cpanic=unwind']" \
    build -q -p zuri-luau-guest --profile luau-guest --target wasm32-wasip1 -Zbuild-std=std,panic_unwind
built=target/wasm32-wasip1/luau-guest/zuri_luau_guest.wasm
bash scripts/cargo-ship.sh --check "$built"
if [ "${1:-}" = "--check" ]; then
    cmp "$built" crates/zuri-core/luau-guest.wasm || { echo "error: crates/zuri-core/luau-guest.wasm is not what its source builds; run $0" >&2; exit 1; }
else
    cp "$built" crates/zuri-core/luau-guest.wasm
fi
ls -l crates/zuri-core/luau-guest.wasm
