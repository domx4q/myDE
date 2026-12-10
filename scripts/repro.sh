#!/bin/sh
# Builds the exam program reproducibly: the same source gives the same file, byte for byte, on any
# x86-64 Linux machine. Anyone can rebuild it from source and compare the SHA-256 with the file
# in the archive.
#   scripts/repro.sh            with rustup (installs the pinned Rust version if needed)
#   scripts/repro.sh --docker   in the official rust image, nothing installed on the machine
# Prints the SHA-256 and the path of the built file (target/repro/…/myde).
# MYDE_FEATURES: functions built in (default: alltag); MYDE_EMBED_NOTES: notes folder to embed.
# Same file needs: same source, same Rust version (below), same features and notes.
set -eu
rust=1.85.1
# MYDE_TARGET: another musl target, e.g. aarch64-unknown-linux-musl (built on such a machine).
target=${MYDE_TARGET:-x86_64-unknown-linux-musl}
repo=$(cd "$(dirname "$0")/.." && pwd)
features=${MYDE_FEATURES:-alltag}

case ${1:-} in
--docker)
    command -v docker >/dev/null 2>&1 || {
        echo "FEHLER: docker fehlt" >&2
        exit 1
    }
    # Source read-only at /src; the output folder is the only thing written on the host.
    mkdir -p "$repo/target/repro"
    # The notes mount as arguments of their own: its path may contain spaces.
    set --
    if [ -n "${MYDE_EMBED_NOTES:-}" ]; then
        set -- -v "$(cd "$MYDE_EMBED_NOTES" && pwd):/notes:ro" -e MYDE_EMBED_NOTES=/notes
    fi
    exec docker run --rm -v "$repo:/src:ro" -v "$repo/target/repro:/out" -e MYDE_FEATURES="$features" -e MYDE_TARGET="$target" \
        -e REPRO_OUT=/out -e REPRO_HOST_OUT="$repo/target/repro" -e REPRO_OWNER="$(id -u):$(id -g)" \
        "$@" "rust:$rust-bookworm" sh /src/scripts/repro.sh --inside
    ;;
--inside)
    rustup target add "$target" >/dev/null 2>&1
    out=$REPRO_OUT
    ;;
'')
    command -v rustup >/dev/null 2>&1 || {
        echo "FEHLER: rustup fehlt – oder: scripts/repro.sh --docker" >&2
        exit 1
    }
    rustup toolchain install "$rust" --profile minimal --target "$target" >/dev/null 2>&1 ||
        rustup toolchain install "$rust" --profile minimal --target "$target"
    export RUSTUP_TOOLCHAIN=$rust
    out=$repo/target/repro
    ;;
*)
    echo "Aufruf: scripts/repro.sh [--docker]" >&2
    exit 2
    ;;
esac

# Nothing machine-specific may reach the file: every local path is mapped to a fixed name (the
# last matching mapping wins), the Rust source the toolchain may carry back to /rustc/<commit>,
# and the linker is the one shipped with Rust instead of the system's.
cargo_home=${CARGO_HOME:-$HOME/.cargo}
sysroot=$(rustc --print sysroot)
commit=$(rustc -vV | sed -n 's/^commit-hash: //p')
export CARGO_TARGET_DIR="$out/build"
export SOURCE_DATE_EPOCH=0
# Separated by 0x1f instead of spaces (RUSTFLAGS): the paths may contain spaces.
sep=$(printf '\037')
unset RUSTFLAGS
export CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=$cargo_home=/cargo$sep--remap-path-prefix=$repo=/src\
$sep--remap-path-prefix=$CARGO_TARGET_DIR=/target\
$sep--remap-path-prefix=$sysroot/lib/rustlib/src/rust=/rustc/$commit$sep-Clinker=rust-lld$sep-Clinker-flavor=ld.lld"
if [ -n "${MYDE_EMBED_NOTES:-}" ]; then
    # Absolute: the build script that packs them runs in crates/myde.
    MYDE_EMBED_NOTES=$(cd "$MYDE_EMBED_NOTES" && pwd)
    export MYDE_EMBED_NOTES
    features="$features embedded-notes"
fi
cargo build --release --locked --target "$target" -p myde -q --no-default-features --features "$features" \
    --manifest-path "$repo/Cargo.toml"
bin=$CARGO_TARGET_DIR/$target/release/myde
cp "$bin" "$out/myde"
# The container runs as root; hand the output back to the caller.
if [ -n "${REPRO_OWNER:-}" ]; then
    chown -R "$REPRO_OWNER" "$out"
fi
echo "Rust $(rustc -V | cut -d' ' -f2), Funktionen: $features"
(cd "$out" && sha256sum myde)
echo "${REPRO_HOST_OUT:-$repo/target/repro}/myde"
