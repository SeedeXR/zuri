#!/usr/bin/env bash
# cargo, for binaries that ship (the npm wasm, the Unity and Unreal libraries).
#
#   bash scripts/cargo-ship.sh build -p zuri-ffi --release ...   cargo with path remapping
#   bash scripts/cargo-ship.sh --scrub <binary>...               write over the paths C/C++ objects keep
#   bash scripts/cargo-ship.sh --check <binary>...               fail if one embeds this build's paths
#
# Panic messages embed source paths, which would carry the builder's home directory into
# what we publish. The remap is passed as `--config build.rustflags`, so paths with spaces
# work and flags from cargo config files still apply. A RUSTFLAGS variable or a
# `target.<triple>.rustflags` entry replaces `build.rustflags` (cargo's rule), which is what
# `--check` is for: run it on every binary before it ships.
# (Cargo's own `trim-paths` profile option does all this, but is not stable in 1.98.)
# ZURI_RUSTFLAGS, flags separated by spaces, join the remap there (a RUSTFLAGS would replace it).
set -euo pipefail
# Paths as the compiler writes them: on Windows (Git Bash) that is C:\... not /c/...
native() { cygpath -w "$1" 2>/dev/null || echo "$1"; }
# Where this build's sources live: the repository, cargo's registry, the toolchain.
ROOT="$(native "$(cd "$(dirname "$0")/.." && pwd)")"
CARGO_DIR="$(native "${CARGO_HOME:-$HOME/.cargo}")"
SYSROOT="$(cd "$(dirname "$0")/.." && rustc --print sysroot)"

if [ "${1:-}" = "--scrub" ]; then
    # A C or C++ object (Luau's, built by `cc`) is named by where it was built, and MSVC's
    # archives keep that whole path, which rustc's remap cannot reach. The repository's
    # path where it begins one in the target folder (only built things are there: a Rust
    # panic's path is of a source, which `--check` still catches) is written over in place
    # as `zuri...` of the same length, so an archive's offsets and sizes stay right. (Raw:
    # a perl that writes CRLF would break the binary.)
    shift
    for binary in "$@"; do
        P="$ROOT" perl -e 'local $/; open my $f, "<:raw", $ARGV[0] or die "$ARGV[0]: $!"; my $b = <$f>; close $f;
            my $p = $ENV{P}; my $r = substr("zuri" . "." x length($p), 0, length($p));
            $b =~ s/\Q$p\E(?=[\\\/]target[\\\/])/$r/g or exit 0;
            open $f, ">:raw", $ARGV[0] or die "$ARGV[0]: $!"; print $f $b; close $f' "$binary"
    done
    exit 0
fi

if [ "${1:-}" = "--check" ]; then
    shift
    for binary in "$@"; do
        [ -r "$binary" ] || { echo "error: no $binary to check" >&2; exit 1; }
        # This build's three source roots, and the home directory for anything else under
        # it (a path dependency, say). Except on GitHub's macOS runners: Rust's own standard
        # library was built on one, and carries its home directory, /Users/runner.
        home="$(native "$HOME")"
        [ "$home" != /Users/runner ] || home="$ROOT"
        for prefix in "$ROOT" "$CARGO_DIR" "$SYSROOT" "$home"; do
            if LC_ALL=C grep -qaF "$prefix" "$binary"; then
                echo "error: $binary embeds $prefix. Is RUSTFLAGS set, or target.<triple>.rustflags in a cargo config? They override the remap in $0." >&2
                # The text around the first five, so a C/C++ path (the remap can't reach it) is told from a Rust one.
                P="$prefix" perl -0777 -ne 'my $p = quotemeta $ENV{P}; my %seen; while (/([\x20-\x7e]{0,60}$p[\x20-\x7e]{0,100})/g) { print "  $1\n" unless $seen{$1}++; last if keys %seen >= 5 }' "$binary" >&2
                exit 1
            fi
        done
    done
    exit 0
fi

# Luau checks its own asserts unless NDEBUG is defined, and each carries its source's path in
# the cargo registry; luau0-src 0.24 no longer defines NDEBUG for a release build (0.12 did).
# What ships is built without them (faster too); debug builds and tests keep them. (Luau's
# own variable: it reaches only Luau, and a change of it builds Luau again.)
export LUAU_CXXFLAGS="${LUAU_CXXFLAGS:-} -DNDEBUG"

remap() { printf "'--remap-path-prefix=%s=%s'" "$1" "$2"; }
extra=""
set -f # (split on spaces, not globbed; a ' would end the flag's TOML string)
for flag in ${ZURI_RUSTFLAGS:-}; do
    case "$flag" in *"'"*) echo "error: ZURI_RUSTFLAGS: no ' in a flag: $flag" >&2; exit 1 ;; esac
    extra="$extra, '$flag'"
done
set +f
exec cargo --config "build.rustflags=[$(remap "$ROOT" zuri), $(remap "$CARGO_DIR" cargo), $(remap "$SYSROOT" rust)$extra]" "$@"
